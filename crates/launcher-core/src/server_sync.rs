use crate::LoaderRef;
use crate::http;
use crate::server_status::parse_server_address;
use anyhow::{Context, Result, bail};
use mossbridge_protocol::{
    ManifestSide as SyncFileSide, ServerFile as UpdateFile, ServerManifest as UpdateManifest,
};
use reqwest::{Url, redirect::Policy};
use serde::Serialize;
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
const MANIFEST_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const MANIFEST_PROBE_BUDGET: Duration = Duration::from_secs(5);
const UPDATE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSyncStatus {
    pub supported: bool,
    pub manifest_url: Option<String>,
    pub insecure_transport: bool,
    pub name: Option<String>,
    pub pack_version: Option<String>,
    pub revision: Option<String>,
    pub minecraft: Option<String>,
    pub loader: Option<LoaderRef>,
    pub auto_join: Option<bool>,
    pub file_count: usize,
    pub missing_files: usize,
    pub mismatched_files: usize,
    pub update_bytes: u64,
}

impl ServerSyncStatus {
    fn unsupported() -> Self {
        Self {
            supported: false,
            manifest_url: None,
            insecure_transport: false,
            name: None,
            pack_version: None,
            revision: None,
            minecraft: None,
            loader: None,
            auto_join: None,
            file_count: 0,
            missing_files: 0,
            mismatched_files: 0,
            update_bytes: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSyncApplied {
    pub revision: String,
    pub updated_files: usize,
    pub skipped_files: usize,
    pub downloaded_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct FileCheck {
    missing: usize,
    mismatched: usize,
    update_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LocalFileState {
    Missing,
    Mismatched,
    Current,
}

pub fn check_server_sync(server: &str, game_root: &Path) -> Result<ServerSyncStatus> {
    check_server_sync_with_manifest(server, game_root, None)
}

pub fn check_server_sync_with_manifest(
    server: &str,
    game_root: &Path,
    manifest_override: Option<&str>,
) -> Result<ServerSyncStatus> {
    let Some((manifest, url)) = resolve_manifest(server, manifest_override)? else {
        return Ok(ServerSyncStatus::unsupported());
    };
    let check = inspect_local_files(&manifest.files, game_root)?;
    Ok(ServerSyncStatus {
        supported: true,
        insecure_transport: Url::parse(&url).is_ok_and(|url| url.scheme() == "http"),
        manifest_url: Some(url),
        name: Some(manifest.name),
        pack_version: Some(manifest.pack_version),
        revision: Some(manifest.revision),
        minecraft: manifest.minecraft,
        loader: manifest.loader,
        auto_join: manifest.auto_join,
        file_count: manifest.files.len(),
        missing_files: check.missing,
        mismatched_files: check.mismatched,
        update_bytes: check.update_bytes,
    })
}

pub fn apply_server_sync(
    server: &str,
    game_root: &Path,
    manifest_override: Option<&str>,
) -> Result<ServerSyncApplied> {
    let Some((manifest, manifest_url)) = resolve_manifest(server, manifest_override)? else {
        bail!("server does not advertise a Mossbridge update manifest");
    };

    let client = http::client_with_timeout(UPDATE_REQUEST_TIMEOUT)?;
    let base_url = Url::parse(&manifest_url).context("invalid manifest URL")?;
    let client_file_count = manifest
        .files
        .iter()
        .filter(|file| file.side != SyncFileSide::Server)
        .count();
    let mut updated_files = 0_usize;
    let mut downloaded_bytes = 0_u64;

    for file in &manifest.files {
        if file.side == SyncFileSide::Server {
            continue;
        }
        if inspect_local_file(file, game_root)? == LocalFileState::Current {
            continue;
        }

        let download_url = base_url
            .join(&file.url)
            .with_context(|| format!("invalid download URL for {}", file.path))?;
        let downloaded = http::download_if_needed_sha256(
            &client,
            download_url.as_str(),
            &game_root.join(&file.path),
            Some(&file.sha256),
            Some(file.size),
        )?;
        if downloaded {
            updated_files += 1;
            downloaded_bytes = downloaded_bytes.saturating_add(file.size);
        }
    }

    Ok(ServerSyncApplied {
        revision: manifest.revision,
        updated_files,
        skipped_files: client_file_count.saturating_sub(updated_files),
        downloaded_bytes,
    })
}

fn resolve_manifest(
    server: &str,
    manifest_override: Option<&str>,
) -> Result<Option<(UpdateManifest, String)>> {
    let (host, port) = parse_server_address(server)?;
    let started = Instant::now();

    for url in manifest_candidates(&host, port, manifest_override) {
        let remaining = MANIFEST_PROBE_BUDGET.saturating_sub(started.elapsed());
        if remaining < Duration::from_millis(100) {
            break;
        }
        let client = manifest_client(MANIFEST_REQUEST_TIMEOUT.min(remaining))?;
        let Ok(manifest) = fetch_manifest(&client, &url) else {
            continue;
        };
        if !manifest_matches_server(&manifest, &host, port) {
            continue;
        }

        validate_manifest(&manifest, &url)?;
        return Ok(Some((manifest, url)));
    }

    Ok(None)
}

fn manifest_client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    let redirects = Policy::custom(|attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("too many manifest redirects");
        }
        let Some(previous) = attempt.previous().last() else {
            return attempt.error("manifest redirect chain is empty");
        };
        let current = attempt.url();
        if previous.host_str() != current.host_str() {
            return attempt.error("cross-host manifest redirect blocked");
        }
        if previous.scheme() == "https" && current.scheme() != "https" {
            return attempt.error("HTTPS manifest downgrade blocked");
        }
        if !matches!(current.scheme(), "http" | "https") {
            return attempt.error("unsupported manifest redirect scheme");
        }
        attempt.follow()
    });

    http::client_with_timeout_and_redirects(timeout, redirects)
}

fn manifest_candidates(host: &str, port: u16, override_url: Option<&str>) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |candidate: String| {
        if seen.insert(candidate.clone()) {
            candidates.push(candidate);
        }
    };

    if let Some(url) = override_url.map(str::trim).filter(|url| !url.is_empty())
        && let Ok(url) = Url::parse(url)
        && matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && !url_contains_credentials(&url)
    {
        push(url.to_string());
    }

    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if let Some(next_port) = port.checked_add(1) {
        push(format!("https://{host}:{next_port}/manifest.json"));
        push(format!("http://{host}:{next_port}/manifest.json"));
    }
    push(format!("https://{host}/.well-known/mossbridge.json"));
    push(format!("http://{host}/.well-known/mossbridge.json"));
    candidates
}

fn url_contains_credentials(url: &Url) -> bool {
    !url.username().is_empty()
        || url
            .as_str()
            .split('/')
            .nth(2)
            .is_some_and(|authority| authority.contains('@'))
}

fn fetch_manifest(client: &reqwest::blocking::Client, url: &str) -> Result<UpdateManifest> {
    let response = client
        .get(url)
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_MANIFEST_BYTES as u64)
    {
        bail!("manifest exceeds {MAX_MANIFEST_BYTES} bytes");
    }

    let mut body = Vec::new();
    response
        .take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut body)?;
    if body.len() > MAX_MANIFEST_BYTES {
        bail!("manifest exceeds {MAX_MANIFEST_BYTES} bytes");
    }

    serde_json::from_slice(&body).with_context(|| format!("parse manifest from {url}"))
}

fn manifest_matches_server(manifest: &UpdateManifest, host: &str, port: u16) -> bool {
    let Some(advertised) = manifest.server.as_deref() else {
        return false;
    };
    let Ok((advertised_host, advertised_port)) = parse_server_address(advertised) else {
        return false;
    };
    advertised_host.eq_ignore_ascii_case(host) && advertised_port == port
}

fn validate_manifest(manifest: &UpdateManifest, manifest_url: &str) -> Result<()> {
    mossbridge_protocol::validate_manifest(manifest, manifest_url)
}

fn inspect_local_files(files: &[UpdateFile], game_root: &Path) -> Result<FileCheck> {
    let mut check = FileCheck::default();

    for file in files {
        if file.side == SyncFileSide::Server {
            continue;
        }

        match inspect_local_file(file, game_root)? {
            LocalFileState::Current => {}
            LocalFileState::Missing => {
                check.missing += 1;
                check.update_bytes = check.update_bytes.saturating_add(file.size);
            }
            LocalFileState::Mismatched => {
                check.mismatched += 1;
                check.update_bytes = check.update_bytes.saturating_add(file.size);
            }
        }
    }

    Ok(check)
}

fn inspect_local_file(file: &UpdateFile, game_root: &Path) -> Result<LocalFileState> {
    let path = game_root.join(&file.path);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LocalFileState::Missing);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("inspect {}", path.display()));
        }
    };

    if !metadata.file_type().is_file() || metadata.len() != file.size {
        return Ok(LocalFileState::Mismatched);
    }

    if http::sha256_file(&path)?.eq_ignore_ascii_case(&file.sha256) {
        Ok(LocalFileState::Current)
    } else {
        Ok(LocalFileState::Mismatched)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SyncFileSide, UpdateFile, UpdateManifest, inspect_local_files, manifest_candidates,
        manifest_matches_server, validate_manifest,
    };
    use crate::http;
    use std::fs;
    use std::path::PathBuf;

    fn temporary_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "mossbridge-sync-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn manifest(server: &str) -> UpdateManifest {
        UpdateManifest {
            schema_version: 1,
            name: "Test".to_string(),
            pack_version: "1.0.0".to_string(),
            revision: "a".repeat(64),
            minecraft: Some("1.21.1".to_string()),
            loader: None,
            server: Some(server.to_string()),
            auto_join: Some(true),
            generated_at: None,
            file_count: Some(1),
            total_bytes: None,
            files: vec![UpdateFile {
                path: "mods/example.jar".to_string(),
                sha256: "b".repeat(64),
                size: 5,
                url: "files/mods/example.jar".to_string(),
                side: SyncFileSide::Client,
            }],
        }
    }

    #[test]
    fn candidates_include_next_port_and_well_known() {
        let candidates = manifest_candidates("play.example.com", 25565, None);
        assert!(candidates.contains(&"http://play.example.com:25566/manifest.json".to_string()));
        assert!(
            candidates
                .contains(&"https://play.example.com/.well-known/mossbridge.json".to_string())
        );
    }

    #[test]
    fn server_field_must_match_the_requested_server() {
        assert!(manifest_matches_server(
            &manifest("play.example.com"),
            "play.example.com",
            25565
        ));
        assert!(!manifest_matches_server(
            &manifest("other.example.com"),
            "play.example.com",
            25565
        ));
    }

    #[test]
    fn detects_missing_and_matching_files() {
        let root = temporary_root("files");
        fs::create_dir_all(root.join("mods")).unwrap();
        fs::write(root.join("mods/example.jar"), [1_u8, 2, 3, 4, 5]).unwrap();
        let digest = http::sha256_file(&root.join("mods/example.jar")).unwrap();
        let files = vec![
            UpdateFile {
                path: "mods/example.jar".to_string(),
                sha256: digest,
                size: 5,
                url: "files/mods/example.jar".to_string(),
                side: SyncFileSide::Client,
            },
            UpdateFile {
                path: "config/missing.toml".to_string(),
                sha256: "c".repeat(64),
                size: 12,
                url: "https://cdn.example.com/config/missing.toml".to_string(),
                side: SyncFileSide::Client,
            },
        ];

        let check = inspect_local_files(&files, &root).unwrap();
        assert_eq!(check.missing, 1);
        assert_eq!(check.mismatched, 0);
        assert_eq!(check.update_bytes, 12);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unsafe_or_duplicate_manifest_paths() {
        let mut value = manifest("play.example.com");
        value.files[0].path = "../outside.jar".to_string();
        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_err());

        let mut value = manifest("play.example.com");
        value.files.push(UpdateFile {
            path: "MODS/EXAMPLE.JAR".to_string(),
            sha256: "d".repeat(64),
            size: 5,
            url: "files/mods/example.jar".to_string(),
            side: SyncFileSide::Client,
        });
        value.file_count = Some(2);
        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_err());
    }

    #[test]
    fn rejects_file_directory_conflicts_and_bad_download_urls() {
        let mut value = manifest("play.example.com");
        value.files.push(UpdateFile {
            path: "mods/example.jar/nested.txt".to_string(),
            sha256: "d".repeat(64),
            size: 5,
            url: "files/mods/nested.txt".to_string(),
            side: SyncFileSide::Client,
        });
        value.file_count = Some(2);
        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_err());

        let mut value = manifest("play.example.com");
        value.files[0].url = "file:///etc/passwd".to_string();
        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_err());

        let mut value = manifest("play.example.com");
        value.files[0].url = "files/caf%C3%A9.jar".to_string();
        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_ok());
    }

    #[test]
    fn detects_file_directory_conflicts_even_when_other_names_sort_between() {
        let mut value = manifest("play.example.com");
        value.files[0].path = "mods".to_string();
        value.files.push(UpdateFile {
            path: "mods-extra.jar".to_string(),
            sha256: "c".repeat(64),
            size: 5,
            url: "files/mods-extra.jar".to_string(),
            side: SyncFileSide::Client,
        });
        value.files.push(UpdateFile {
            path: "mods/example.jar".to_string(),
            sha256: "d".repeat(64),
            size: 5,
            url: "files/mods/example.jar".to_string(),
            side: SyncFileSide::Client,
        });
        value.file_count = Some(3);

        assert!(validate_manifest(&value, "http://play.example.com/manifest.json").is_err());
    }
}
