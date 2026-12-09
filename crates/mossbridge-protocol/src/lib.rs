use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use url::Url;

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const MAX_MANIFEST_FILES: usize = 20_000;
pub const MAX_PATH_BYTES: usize = 1024;
pub const MAX_PATH_SEGMENTS: usize = 64;
pub const MAX_URL_BYTES: usize = 8 * 1024;
pub const MAX_CLIENT_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub const MAX_CLIENT_TOTAL_BYTES: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    #[serde(alias = "neoforge")]
    NeoForge,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LoaderRef {
    pub kind: LoaderKind,
    pub version: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ManifestSide {
    #[default]
    Client,
    Server,
    Both,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
    #[serde(default)]
    pub side: ManifestSide,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerManifest {
    pub schema_version: u32,
    pub name: String,
    pub pack_version: String,
    pub revision: String,
    #[serde(default)]
    pub minecraft: Option<String>,
    #[serde(default)]
    pub loader: Option<LoaderRef>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub file_count: Option<usize>,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub files: Vec<ServerFile>,
}

pub fn validate_manifest(manifest: &ServerManifest, manifest_url: &str) -> Result<()> {
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        bail!(
            "unsupported manifest schema version {}",
            manifest.schema_version
        );
    }
    if manifest.name.trim().is_empty() {
        bail!("manifest name is empty");
    }
    if manifest.name.len() > 200 {
        bail!("manifest name is too long");
    }
    if manifest.pack_version.trim().is_empty() {
        bail!("manifest packVersion is empty");
    }
    if manifest.pack_version.len() > 128 {
        bail!("manifest packVersion is too long");
    }
    if manifest
        .file_count
        .is_some_and(|count| count != manifest.files.len())
    {
        bail!("manifest fileCount does not match files");
    }
    if manifest.revision.len() != 64
        || !manifest
            .revision
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("manifest revision is not a SHA-256 digest");
    }

    let total_bytes = validate_file_entries(&manifest.files)?;
    if manifest
        .total_bytes
        .is_some_and(|declared| declared != total_bytes)
    {
        bail!("manifest totalBytes does not match files");
    }

    for file in &manifest.files {
        validate_download_url(manifest_url, &file.url, &file.path)?;
    }
    Ok(())
}

pub fn validate_file_entries(files: &[ServerFile]) -> Result<u64> {
    if files.len() > MAX_MANIFEST_FILES {
        bail!("manifest contains too many files");
    }

    let mut normalized_paths = Vec::with_capacity(files.len());
    let mut seen_paths = HashSet::with_capacity(files.len());
    let mut total_bytes = 0_u64;
    for file in files {
        validate_relative_path(&file.path, "update file path", false)?;
        if file.path.len() > MAX_PATH_BYTES {
            bail!("update path exceeds {MAX_PATH_BYTES} bytes: {}", file.path);
        }
        if file.path.split('/').count() > MAX_PATH_SEGMENTS {
            bail!(
                "update path exceeds {MAX_PATH_SEGMENTS} segments: {}",
                file.path
            );
        }
        let normalized = file.path.to_lowercase();
        if !seen_paths.insert(normalized.clone()) {
            bail!("duplicate update path: {}", file.path);
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            bail!("invalid SHA-256 for {}", file.path);
        }
        if file.size > MAX_CLIENT_FILE_BYTES {
            bail!(
                "update file exceeds {MAX_CLIENT_FILE_BYTES} bytes: {}",
                file.path
            );
        }
        total_bytes = total_bytes
            .checked_add(file.size)
            .context("manifest total size overflow")?;
        if total_bytes > MAX_CLIENT_TOTAL_BYTES {
            bail!("manifest total size exceeds {MAX_CLIENT_TOTAL_BYTES} bytes");
        }
        normalized_paths.push(normalized);
    }

    let files = normalized_paths
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    for path in &normalized_paths {
        for (index, _) in path.match_indices('/') {
            if files.contains(&path[..index]) {
                bail!("update path is both a file and a directory: {path}");
            }
        }
    }
    Ok(total_bytes)
}

pub fn validate_download_url(manifest_url: &str, raw_url: &str, path: &str) -> Result<()> {
    validate_url_text(raw_url, path)?;
    let base = Url::parse(manifest_url).context("invalid manifest URL")?;
    let url = base
        .join(raw_url)
        .with_context(|| format!("invalid download URL for {path}"))?;
    validate_http_url(&url, path)
}

pub fn validate_external_download_url(raw_url: &str, path: &str) -> Result<()> {
    validate_url_text(raw_url, path)?;
    let url = Url::parse(raw_url).with_context(|| format!("invalid download URL for {path}"))?;
    validate_http_url(&url, path)
}

fn validate_url_text(raw_url: &str, path: &str) -> Result<()> {
    if raw_url.is_empty() || raw_url.trim() != raw_url {
        bail!("invalid download URL for {path}");
    }
    if raw_url.len() > MAX_URL_BYTES {
        bail!("download URL is too long for {path}");
    }
    if raw_url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        bail!("download URL contains whitespace or control characters for {path}");
    }
    Ok(())
}

fn validate_http_url(url: &Url, path: &str) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("unsupported download URL scheme for {path}");
    }
    let authority_has_credentials = url
        .as_str()
        .split('/')
        .nth(2)
        .is_some_and(|authority| authority.contains('@'));
    if !url.username().is_empty() || authority_has_credentials {
        bail!("download URL for {path} must not contain credentials");
    }
    Ok(())
}

pub fn compute_revision(
    name: &str,
    pack_version: &str,
    minecraft: &str,
    loader: Option<&LoaderRef>,
    server: &str,
    files: &[ServerFile],
) -> Result<String> {
    let revision_input = serde_json::json!({
        "name": name,
        "packVersion": pack_version,
        "minecraft": minecraft,
        "loader": loader,
        "server": server,
        "files": files,
    });
    let bytes = serde_json::to_vec(&revision_input).context("serialize manifest revision")?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

pub fn validate_relative_path(
    value: &str,
    label: &str,
    allow_directory_suffix: bool,
) -> Result<()> {
    if value.ends_with('/') && !allow_directory_suffix {
        bail!("{label}不能以斜杠结尾：{value}");
    }
    let path = value.trim_end_matches('/');
    if path.is_empty() {
        bail!("{label}为空");
    }
    if path.starts_with('/') || path.contains('\\') {
        bail!("{label}必须是相对路径：{value}");
    }
    if path.chars().any(char::is_control) {
        bail!("{label}包含控制字符：{value}");
    }

    for segment in path.split('/') {
        if segment.is_empty() || matches!(segment, "." | "..") {
            bail!("{label}包含非法路径段：{value}");
        }
        if segment.ends_with(' ')
            || segment.ends_with('.')
            || segment.contains(':')
            || segment
                .chars()
                .any(|character| matches!(character, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            bail!("{label}包含 Windows 不兼容路径段：{value}");
        }

        let stem = segment
            .split('.')
            .next()
            .unwrap_or(segment)
            .trim_end_matches([' ', '.'])
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "CLOCK$"
                | "CONIN$"
                | "CONOUT$"
                | "COM¹"
                | "COM²"
                | "COM³"
                | "LPT¹"
                | "LPT²"
                | "LPT³"
        ) || is_reserved_numbered_device(&stem, "COM")
            || is_reserved_numbered_device(&stem, "LPT");
        if reserved {
            bail!("{label}包含 Windows 保留设备名：{value}");
        }
    }
    Ok(())
}

fn is_reserved_numbered_device(stem: &str, prefix: &str) -> bool {
    stem.strip_prefix(prefix).is_some_and(|suffix| {
        suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit() && suffix != "0"
    })
}
