use crate::http;
use anyhow::{Context, Result, bail};
pub use mossbridge_protocol::{LoaderKind, LoaderRef};
use mossbridge_protocol::{MAX_CLIENT_FILE_BYTES, MAX_CLIENT_TOTAL_BYTES, validate_relative_path};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zip::ZipArchive;

const MODRINTH_INDEX: &str = "modrinth.index.json";
const MAX_ARCHIVE_ENTRIES: usize = 50_000;
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PACK_FILES: usize = 20_000;
const MAX_CENTRAL_DIRECTORY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENTRY_NAME_BYTES: usize = 4 * 1024;
const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const ZIP64_LOCATOR_SIGNATURE: u32 = 0x0706_4b50;
const ZIP64_EOCD_SIGNATURE: u32 = 0x0606_4b50;
const CENTRAL_DIRECTORY_SIGNATURE: u32 = 0x0201_4b50;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PackFormat {
    Modrinth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileSide {
    Client,
    Server,
    Both,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackFile {
    pub path: String,
    pub side: FileSide,
    pub size: u64,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub downloads: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackOverride {
    pub path: String,
    pub size: u64,
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackDescriptor {
    pub format: PackFormat,
    pub name: String,
    pub version: String,
    pub game_version: Option<String>,
    pub loader: Option<LoaderRef>,
    pub files: Vec<PackFile>,
    pub overrides: Vec<PackOverride>,
    pub confidence: f32,
    pub evidence: Vec<String>,
    pub missing: Vec<String>,
    pub warnings: Vec<String>,
}

impl PackDescriptor {
    pub fn total_download_bytes(&self) -> u64 {
        self.files
            .iter()
            .fold(0_u64, |total, file| total.saturating_add(file.size))
    }

    pub fn client_file_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| matches!(file.side, FileSide::Client | FileSide::Both))
            .count()
    }

    pub fn hashed_file_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| file.sha1.is_some() || file.sha512.is_some())
            .count()
    }

    pub fn download_hosts(&self) -> Vec<String> {
        let mut hosts = BTreeSet::new();
        for file in &self.files {
            for download in &file.downloads {
                if let Ok(url) = reqwest::Url::parse(download)
                    && let Some(host) = url.host_str()
                {
                    hosts.insert(host.to_string());
                }
            }
        }
        hosts.into_iter().collect()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInstallReport {
    pub installed_files: usize,
    pub skipped_files: usize,
    pub downloaded_bytes: u64,
    pub override_files: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct PackInstallProgress<'a> {
    pub current: usize,
    pub total: usize,
    pub path: &'a str,
}

#[derive(Debug)]
struct ArchiveEntry {
    name: String,
    size: u64,
    is_dir: bool,
}

#[derive(Debug)]
struct InstallableOverride {
    archive_name: String,
    relative_path: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModrinthIndex {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    #[serde(default)]
    files: Vec<ModrinthFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModrinthFile {
    path: String,
    #[serde(default)]
    hashes: HashMap<String, String>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
    #[serde(default)]
    env: Option<ModrinthEnv>,
}

#[derive(Debug, Default, Deserialize)]
struct ModrinthEnv {
    client: Option<String>,
    server: Option<String>,
}

pub fn inspect_pack(path: &Path) -> Result<PackDescriptor> {
    preflight_archive(path)?;
    let file = File::open(path).with_context(|| format!("无法打开整合包 {}", path.display()))?;
    let mut archive =
        ZipArchive::new(file).with_context(|| format!("无法读取 ZIP 结构 {}", path.display()))?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!(
            "压缩包包含 {} 个条目，超过识别上限 {}",
            archive.len(),
            MAX_ARCHIVE_ENTRIES
        );
    }

    let entries = scan_archive_entries(&mut archive)?;
    let manifest_path = find_modrinth_manifest(&entries)?;
    let root_prefix = manifest_path
        .strip_suffix(MODRINTH_INDEX)
        .unwrap_or_default()
        .trim_end_matches('/');
    let index = read_modrinth_index(&mut archive, &manifest_path)?;

    if index.format_version != 1 {
        bail!(
            "不支持的 Modrinth 清单版本 {}，当前仅支持 formatVersion 1",
            index.format_version
        );
    }
    if index.game != "minecraft" {
        bail!("整合包目标游戏为 {}，不是 Minecraft", index.game);
    }

    let name = index.name.trim();
    if name.is_empty() {
        bail!("Modrinth 清单缺少整合包名称");
    }
    let version = index.version_id.trim();
    if version.is_empty() {
        bail!("Modrinth 清单缺少整合包版本号");
    }

    let mut warnings = Vec::new();
    let mut missing = Vec::new();
    let files = parse_pack_files(index.files, &mut warnings)?;
    let overrides = collect_overrides(&entries, root_prefix)?;
    let (game_version, loader) =
        resolve_dependencies(&index.dependencies, &mut warnings, &mut missing)?;

    if files.is_empty() {
        warnings.push("清单没有远程下载文件，只能依赖 overrides 内容".to_string());
    }

    let mut evidence = vec![
        format!("发现 {manifest_path}"),
        "formatVersion = 1".to_string(),
        "game = minecraft".to_string(),
    ];
    if let Some(loader) = &loader {
        evidence.push(format!("加载器依赖 = {:?} {}", loader.kind, loader.version));
    } else if game_version.is_some() {
        evidence.push("未声明加载器依赖，按 Vanilla 处理".to_string());
    }
    if !overrides.is_empty() {
        evidence.push(format!("发现 {} 个 overrides 文件", overrides.len()));
    }

    let mut confidence = 1.0_f32;
    confidence -= missing.len() as f32 * 0.25;
    if !warnings.is_empty() {
        confidence -= 0.02;
    }

    Ok(PackDescriptor {
        format: PackFormat::Modrinth,
        name: name.to_string(),
        version: version.to_string(),
        game_version,
        loader,
        files,
        overrides,
        confidence: confidence.clamp(0.5, 1.0),
        evidence,
        missing,
        warnings,
    })
}

#[derive(Debug)]
struct CentralDirectorySummary {
    entry_count: u64,
    size: u64,
    offset: u64,
}

fn preflight_archive(path: &Path) -> Result<()> {
    let mut file =
        File::open(path).with_context(|| format!("无法打开整合包 {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("无法读取整合包大小 {}", path.display()))?
        .len();
    let directory = locate_central_directory(&mut file, file_len)?;

    if directory.entry_count > MAX_ARCHIVE_ENTRIES as u64 {
        bail!(
            "压缩包包含 {} 个条目，超过识别上限 {}",
            directory.entry_count,
            MAX_ARCHIVE_ENTRIES
        );
    }
    if directory.size > MAX_CENTRAL_DIRECTORY_BYTES {
        bail!(
            "压缩包中央目录为 {} 字节，超过识别上限 {} 字节",
            directory.size,
            MAX_CENTRAL_DIRECTORY_BYTES
        );
    }
    let directory_end = directory
        .offset
        .checked_add(directory.size)
        .context("ZIP 中央目录范围溢出")?;
    if directory_end > file_len {
        bail!("ZIP 中央目录超出文件范围，压缩包可能已损坏");
    }

    scan_raw_central_directory(&mut file, &directory)
}

fn locate_central_directory(file: &mut File, file_len: u64) -> Result<CentralDirectorySummary> {
    if file_len < 22 {
        bail!("ZIP 文件过小，缺少中央目录结束记录");
    }

    let tail_len = file_len.min(22 + 0xFFFF) as usize;
    file.seek(SeekFrom::Start(file_len - tail_len as u64))
        .context("无法定位 ZIP 中央目录结束记录")?;
    let mut tail = vec![0_u8; tail_len];
    file.read_exact(&mut tail)
        .context("无法读取 ZIP 中央目录结束记录")?;

    for offset in (0..=tail_len - 22).rev() {
        if u32_at(&tail, offset)? != EOCD_SIGNATURE {
            continue;
        }

        let comment_len = usize::from(u16_at(&tail, offset + 20)?);
        if offset + 22 + comment_len != tail_len {
            continue;
        }

        let eocd = &tail[offset..offset + 22];
        let eocd_absolute = file_len - tail_len as u64 + offset as u64;
        return parse_central_directory(file, eocd, eocd_absolute, file_len);
    }

    bail!("ZIP 缺少有效的中央目录结束记录，压缩包可能已损坏")
}

fn parse_central_directory(
    file: &mut File,
    eocd: &[u8],
    eocd_absolute: u64,
    file_len: u64,
) -> Result<CentralDirectorySummary> {
    let disk_number = u32::from(u16_at(eocd, 4)?);
    let directory_disk = u32::from(u16_at(eocd, 6)?);
    let entries_on_disk = u64::from(u16_at(eocd, 8)?);
    let entry_count = u64::from(u16_at(eocd, 10)?);
    let directory_size = u64::from(u32_at(eocd, 12)?);
    let directory_offset = u64::from(u32_at(eocd, 16)?);

    let uses_zip64 = entries_on_disk == u64::from(u16::MAX)
        || entry_count == u64::from(u16::MAX)
        || directory_size == u64::from(u32::MAX)
        || directory_offset == u64::from(u32::MAX);
    if uses_zip64 {
        return read_zip64_central_directory(file, eocd_absolute, file_len);
    }

    if disk_number != 0 || directory_disk != 0 || entries_on_disk != entry_count {
        bail!("不支持分卷 ZIP 整合包");
    }

    Ok(CentralDirectorySummary {
        entry_count,
        size: directory_size,
        offset: directory_offset,
    })
}

fn read_zip64_central_directory(
    file: &mut File,
    eocd_absolute: u64,
    file_len: u64,
) -> Result<CentralDirectorySummary> {
    let locator_offset = eocd_absolute
        .checked_sub(20)
        .context("ZIP64 定位记录缺失")?;
    file.seek(SeekFrom::Start(locator_offset))
        .context("无法定位 ZIP64 中央目录结束记录")?;
    let mut locator = [0_u8; 20];
    file.read_exact(&mut locator)
        .context("无法读取 ZIP64 定位记录")?;
    if u32_at(&locator, 0)? != ZIP64_LOCATOR_SIGNATURE {
        bail!("ZIP64 定位记录签名无效");
    }

    let locator_disk = u32_at(&locator, 4)?;
    let zip64_eocd_offset = u64_at(&locator, 8)?;
    let total_disks = u32_at(&locator, 16)?;
    if locator_disk != 0 || total_disks > 1 {
        bail!("不支持分卷 ZIP64 整合包");
    }
    let zip64_end = zip64_eocd_offset
        .checked_add(56)
        .context("ZIP64 中央目录结束记录范围溢出")?;
    if zip64_end > file_len {
        bail!("ZIP64 中央目录结束记录超出文件范围");
    }

    file.seek(SeekFrom::Start(zip64_eocd_offset))
        .context("无法定位 ZIP64 中央目录结束记录")?;
    let mut eocd = [0_u8; 56];
    file.read_exact(&mut eocd)
        .context("无法读取 ZIP64 中央目录结束记录")?;
    if u32_at(&eocd, 0)? != ZIP64_EOCD_SIGNATURE {
        bail!("ZIP64 中央目录结束记录签名无效");
    }
    if u64_at(&eocd, 4)? < 44 {
        bail!("ZIP64 中央目录结束记录长度无效");
    }

    let disk_number = u32_at(&eocd, 16)?;
    let directory_disk = u32_at(&eocd, 20)?;
    let entries_on_disk = u64_at(&eocd, 24)?;
    let entry_count = u64_at(&eocd, 32)?;
    let directory_size = u64_at(&eocd, 40)?;
    let directory_offset = u64_at(&eocd, 48)?;
    if disk_number != 0 || directory_disk != 0 || entries_on_disk != entry_count {
        bail!("不支持分卷 ZIP64 整合包");
    }

    Ok(CentralDirectorySummary {
        entry_count,
        size: directory_size,
        offset: directory_offset,
    })
}

fn scan_raw_central_directory(file: &mut File, directory: &CentralDirectorySummary) -> Result<()> {
    file.seek(SeekFrom::Start(directory.offset))
        .context("无法定位 ZIP 中央目录")?;

    let mut seen_paths = HashSet::new();
    let mut consumed = 0_u64;
    for index in 0..directory.entry_count {
        let mut header = [0_u8; 46];
        file.read_exact(&mut header)
            .with_context(|| format!("无法读取 ZIP 中央目录条目 {index}"))?;
        if u32_at(&header, 0)? != CENTRAL_DIRECTORY_SIGNATURE {
            bail!("ZIP 中央目录条目 {index} 签名无效");
        }

        let name_len = usize::from(u16_at(&header, 28)?);
        let extra_len = usize::from(u16_at(&header, 30)?);
        let comment_len = usize::from(u16_at(&header, 32)?);
        if name_len == 0 {
            bail!("压缩包包含空路径条目");
        }
        if name_len > MAX_ENTRY_NAME_BYTES {
            bail!("压缩包条目名称超过识别上限 {} 字节", MAX_ENTRY_NAME_BYTES);
        }

        let record_size = 46_u64
            .checked_add(name_len as u64)
            .and_then(|size| size.checked_add(extra_len as u64))
            .and_then(|size| size.checked_add(comment_len as u64))
            .context("ZIP 中央目录条目长度溢出")?;
        let record_end = consumed
            .checked_add(record_size)
            .context("ZIP 中央目录条目范围溢出")?;
        if record_end > directory.size {
            bail!("ZIP 中央目录条目 {index} 超出目录范围");
        }

        let mut raw_name = vec![0_u8; name_len];
        file.read_exact(&mut raw_name)
            .with_context(|| format!("无法读取 ZIP 中央目录条目 {index} 的名称"))?;
        let name = String::from_utf8_lossy(&raw_name);
        validate_relative_path(&name, "压缩包条目", name.ends_with('/'))?;

        let normalized = name.trim_end_matches('/').to_lowercase();
        if !seen_paths.insert(normalized) {
            bail!("压缩包包含重复或大小写冲突条目：{name}");
        }

        let remainder = u64::from(u16_at(&header, 30)?) + u64::from(u16_at(&header, 32)?);
        file.seek(SeekFrom::Current(remainder as i64))
            .context("无法跳过 ZIP 中央目录扩展字段")?;
        consumed = record_end;
    }

    Ok(())
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16> {
    let value = bytes.get(offset..offset + 2).context("ZIP 记录不完整")?;
    Ok(u16::from_le_bytes([value[0], value[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32> {
    let value = bytes.get(offset..offset + 4).context("ZIP 记录不完整")?;
    Ok(u32::from_le_bytes([value[0], value[1], value[2], value[3]]))
}

fn u64_at(bytes: &[u8], offset: usize) -> Result<u64> {
    let value = bytes.get(offset..offset + 8).context("ZIP 记录不完整")?;
    Ok(u64::from_le_bytes([
        value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7],
    ]))
}

fn scan_archive_entries(archive: &mut ZipArchive<File>) -> Result<Vec<ArchiveEntry>> {
    let mut entries = Vec::with_capacity(archive.len());

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .with_context(|| format!("读取压缩包条目 {index} 失败"))?;
        let name = entry.name().to_string();
        if name.is_empty() {
            bail!("压缩包包含空路径条目");
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("压缩包包含不支持的符号链接：{name}");
        }
        validate_relative_path(&name, "压缩包条目", entry.is_dir())?;
        entries.push(ArchiveEntry {
            name,
            size: entry.size(),
            is_dir: entry.is_dir(),
        });
    }

    Ok(entries)
}

fn find_modrinth_manifest(entries: &[ArchiveEntry]) -> Result<String> {
    let suffix = format!("/{MODRINTH_INDEX}");
    let matches = entries
        .iter()
        .filter(|entry| !entry.is_dir)
        .filter_map(|entry| {
            if entry.name == MODRINTH_INDEX {
                return Some(entry.name.clone());
            }

            let prefix = entry.name.strip_suffix(&suffix)?;
            (!prefix.contains('/')).then(|| entry.name.clone())
        })
        .collect::<Vec<_>>();

    match matches.as_slice() {
        [] => bail!("未找到 {MODRINTH_INDEX}，这不是可识别的 Modrinth .mrpack 整合包"),
        [manifest] => Ok(manifest.clone()),
        _ => bail!("压缩包包含多个 {MODRINTH_INDEX}，无法确定有效清单"),
    }
}

fn read_modrinth_index(
    archive: &mut ZipArchive<File>,
    manifest_path: &str,
) -> Result<ModrinthIndex> {
    let entry = archive
        .by_name(manifest_path)
        .with_context(|| format!("读取 {manifest_path} 失败"))?;
    if entry.size() > MAX_MANIFEST_BYTES {
        bail!(
            "{manifest_path} 大小为 {} 字节，超过识别上限 {} 字节",
            entry.size(),
            MAX_MANIFEST_BYTES
        );
    }

    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("解压 {manifest_path} 失败"))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        bail!("{manifest_path} 解压后超过识别上限");
    }

    serde_json::from_slice(&bytes)
        .with_context(|| format!("{manifest_path} 不是有效的 Modrinth JSON 清单"))
}

fn parse_pack_files(
    raw_files: Vec<ModrinthFile>,
    warnings: &mut Vec<String>,
) -> Result<Vec<PackFile>> {
    if raw_files.len() > MAX_PACK_FILES {
        bail!(
            "清单包含 {} 个文件，超过识别上限 {}",
            raw_files.len(),
            MAX_PACK_FILES
        );
    }

    let mut files = Vec::with_capacity(raw_files.len());
    let mut seen_paths = HashSet::new();
    let mut http_files = 0_usize;
    let mut missing_hash_files = 0_usize;
    let mut unknown_env_files = 0_usize;
    let mut total_download_bytes = 0_u64;

    for file in raw_files {
        validate_relative_path(&file.path, "清单文件路径", false)?;
        let normalized_path = file.path.to_lowercase();
        if !seen_paths.insert(normalized_path) {
            bail!("清单包含大小写冲突或重复的文件路径：{}", file.path);
        }

        if file.downloads.is_empty() {
            bail!("文件 {} 没有下载地址", file.path);
        }

        let mut downloads = Vec::with_capacity(file.downloads.len());
        let mut uses_http = false;
        for download in file.downloads {
            let url = reqwest::Url::parse(&download)
                .with_context(|| format!("文件 {} 的下载地址无效", file.path))?;
            match url.scheme() {
                "https" => {}
                "http" => uses_http = true,
                scheme => bail!("文件 {} 使用不支持的下载协议 {scheme}", file.path),
            }
            if url.host_str().is_none() {
                bail!("文件 {} 的下载地址缺少主机名", file.path);
            }
            downloads.push(url.to_string());
        }
        if uses_http {
            http_files += 1;
        }

        let sha1 = parse_hash(&file.hashes, "sha1", 40)?;
        let sha512 = parse_hash(&file.hashes, "sha512", 128)?;
        if sha1.is_none() && sha512.is_none() {
            missing_hash_files += 1;
        }
        total_download_bytes = total_download_bytes
            .checked_add(file.file_size)
            .with_context(|| format!("清单声明的文件总大小溢出：{}", file.path))?;

        let side = file_side(file.env.as_ref());
        if file.env.as_ref().is_some_and(|env| {
            env_value_is_invalid(env.client.as_deref())
                || env_value_is_invalid(env.server.as_deref())
        }) {
            unknown_env_files += 1;
        }

        files.push(PackFile {
            path: file.path,
            side,
            size: file.file_size,
            sha1,
            sha512,
            downloads,
        });
    }

    if http_files > 0 {
        warnings.push(format!(
            "{http_files} 个文件提供 HTTP 下载地址，建议核对下载源可信度"
        ));
    }
    if missing_hash_files > 0 {
        warnings.push(format!(
            "{missing_hash_files} 个文件缺少 SHA-1/SHA-512 校验值"
        ));
    }
    if unknown_env_files > 0 {
        warnings.push(format!(
            "{unknown_env_files} 个文件的 client/server 环境标记无法识别"
        ));
    }

    Ok(files)
}

fn parse_hash(
    hashes: &HashMap<String, String>,
    algorithm: &str,
    expected_length: usize,
) -> Result<Option<String>> {
    let Some(hash) = hashes.get(algorithm) else {
        return Ok(None);
    };
    let hash = hash.trim().to_ascii_lowercase();
    if hash.len() != expected_length || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("{algorithm} 校验值格式无效");
    }
    Ok(Some(hash))
}

fn file_side(env: Option<&ModrinthEnv>) -> FileSide {
    let Some(env) = env else {
        return FileSide::Both;
    };

    match (
        env.client.as_deref() == Some("unsupported"),
        env.server.as_deref() == Some("unsupported"),
    ) {
        (true, false) => FileSide::Server,
        (false, true) => FileSide::Client,
        _ => FileSide::Both,
    }
}

fn env_value_is_invalid(value: Option<&str>) -> bool {
    value.is_some_and(|value| !matches!(value, "required" | "optional" | "unsupported"))
}

fn resolve_dependencies(
    dependencies: &HashMap<String, String>,
    warnings: &mut Vec<String>,
    missing: &mut Vec<String>,
) -> Result<(Option<String>, Option<LoaderRef>)> {
    let mut game_version = None;
    let mut loaders = Vec::new();
    let mut unknown = Vec::new();

    for (key, value) in dependencies {
        let value = value.trim();
        if value.is_empty() {
            bail!("依赖项 {key} 缺少版本号");
        }

        match key.as_str() {
            "minecraft" => game_version = Some(value.to_string()),
            "neoforge" => loaders.push(LoaderRef {
                kind: LoaderKind::NeoForge,
                version: value.to_string(),
            }),
            "forge" => loaders.push(LoaderRef {
                kind: LoaderKind::Forge,
                version: value.to_string(),
            }),
            "fabric-loader" | "fabric" => loaders.push(LoaderRef {
                kind: LoaderKind::Fabric,
                version: value.to_string(),
            }),
            "quilt-loader" | "quilt" => loaders.push(LoaderRef {
                kind: LoaderKind::Quilt,
                version: value.to_string(),
            }),
            _ => unknown.push(key.clone()),
        }
    }

    match loaders.len() {
        0 => {}
        1 => {}
        _ => bail!("清单声明了多个加载器依赖，无法确定启动环境"),
    }

    if game_version.is_none() {
        missing.push("dependencies.minecraft".to_string());
    }
    if !unknown.is_empty() {
        unknown.sort();
        warnings.push(format!("存在未识别的依赖项：{}", unknown.join(", ")));
    }

    Ok((game_version, loaders.into_iter().next()))
}

fn collect_overrides(entries: &[ArchiveEntry], root_prefix: &str) -> Result<Vec<PackOverride>> {
    let mut overrides = Vec::new();

    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        for (directory, source) in [
            ("overrides", "overrides"),
            ("client-overrides", "client-overrides"),
            ("server-overrides", "server-overrides"),
        ] {
            let prefix = if root_prefix.is_empty() {
                format!("{directory}/")
            } else {
                format!("{root_prefix}/{directory}/")
            };
            let Some(relative) = entry.name.strip_prefix(&prefix) else {
                continue;
            };

            validate_relative_path(relative, "overrides 路径", false)?;
            overrides.push(PackOverride {
                path: relative.to_string(),
                size: entry.size,
                source: source.to_string(),
            });
            break;
        }
    }

    Ok(overrides)
}

pub fn install_pack<F>(
    pack_path: &Path,
    game_root: &Path,
    mut progress: F,
) -> Result<PackInstallReport>
where
    F: FnMut(PackInstallProgress<'_>),
{
    let descriptor = inspect_pack(pack_path)?;
    fs::create_dir_all(game_root)
        .with_context(|| format!("创建游戏目录 {} 失败", game_root.display()))?;
    let game_root = fs::canonicalize(game_root)
        .with_context(|| format!("解析游戏目录 {} 失败", game_root.display()))?;
    let overrides = scan_installable_overrides(pack_path)?;
    let client_files = descriptor
        .files
        .iter()
        .filter(|file| matches!(file.side, FileSide::Client | FileSide::Both))
        .collect::<Vec<_>>();
    validate_install_plan(&client_files, &overrides)?;
    let total = client_files.len() + overrides.len();
    let client = http::client()?;
    let mut report = PackInstallReport::default();
    let mut current = 0_usize;

    for file in client_files {
        current += 1;
        progress(PackInstallProgress {
            current,
            total,
            path: &file.path,
        });
        let destination = safe_destination(&game_root, &file.path)?;
        let download_url = file
            .downloads
            .first()
            .with_context(|| format!("整合包文件 {} 没有下载地址", file.path))?;
        let changed = if let Some(sha512) = file.sha512.as_deref() {
            http::download_if_needed_sha512(
                &client,
                download_url,
                &destination,
                Some(sha512),
                Some(file.size),
            )?
        } else if let Some(sha1) = file.sha1.as_deref() {
            http::download_if_needed(
                &client,
                download_url,
                &destination,
                Some(sha1),
                Some(file.size),
            )?
        } else {
            bail!("整合包文件 {} 缺少 SHA-1/SHA-512 校验值", file.path);
        };
        if changed {
            report.installed_files += 1;
            report.downloaded_bytes = report
                .downloaded_bytes
                .checked_add(file.size)
                .context("整合包下载大小溢出")?;
        } else {
            report.skipped_files += 1;
        }
    }

    if !overrides.is_empty() {
        let file = File::open(pack_path)
            .with_context(|| format!("无法打开整合包 {}", pack_path.display()))?;
        let mut archive = ZipArchive::new(file)
            .with_context(|| format!("无法读取 ZIP 结构 {}", pack_path.display()))?;
        for override_entry in &overrides {
            current += 1;
            progress(PackInstallProgress {
                current,
                total,
                path: &override_entry.relative_path,
            });
            let entry = archive
                .by_name(&override_entry.archive_name)
                .with_context(|| {
                    format!("读取 overrides 条目 {} 失败", override_entry.archive_name)
                })?;
            let destination = safe_destination(&game_root, &override_entry.relative_path)?;
            write_override_atomic(entry, &destination, override_entry.size)?;
            report.override_files += 1;
        }
    }

    Ok(report)
}

fn validate_install_plan(
    client_files: &[&PackFile],
    overrides: &[InstallableOverride],
) -> Result<()> {
    let mut total_bytes = 0_u64;
    let mut paths = HashSet::new();

    for file in client_files {
        if file.sha1.is_none() && file.sha512.is_none() {
            bail!("整合包文件 {} 缺少 SHA-1/SHA-512 校验值", file.path);
        }
        if file.size > MAX_CLIENT_FILE_BYTES {
            bail!(
                "整合包文件 {} 超过单文件大小上限：{} 字节",
                file.path,
                file.size
            );
        }
        total_bytes = total_bytes
            .checked_add(file.size)
            .context("整合包文件总大小溢出")?;
        if total_bytes > MAX_CLIENT_TOTAL_BYTES {
            bail!("整合包客户端文件总大小超过安装上限");
        }
        paths.insert(file.path.to_lowercase());
    }

    for entry in overrides {
        if entry.size > MAX_CLIENT_FILE_BYTES {
            bail!(
                "overrides 文件 {} 超过单文件大小上限：{} 字节",
                entry.relative_path,
                entry.size
            );
        }
        total_bytes = total_bytes
            .checked_add(entry.size)
            .context("整合包安装总大小溢出")?;
        if total_bytes > MAX_CLIENT_TOTAL_BYTES {
            bail!("整合包安装总大小超过上限");
        }
        paths.insert(entry.relative_path.to_lowercase());
    }

    for path in &paths {
        for (index, _) in path.match_indices('/') {
            if paths.contains(&path[..index]) {
                bail!("整合包安装路径同时作为文件和目录：{path}");
            }
        }
    }

    Ok(())
}

fn scan_installable_overrides(pack_path: &Path) -> Result<Vec<InstallableOverride>> {
    preflight_archive(pack_path)?;
    let file =
        File::open(pack_path).with_context(|| format!("无法打开整合包 {}", pack_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("无法读取 ZIP 结构 {}", pack_path.display()))?;
    let entries = scan_archive_entries(&mut archive)?;
    let manifest_path = find_modrinth_manifest(&entries)?;
    let root_prefix = manifest_path
        .strip_suffix(MODRINTH_INDEX)
        .unwrap_or_default()
        .trim_end_matches('/');
    let mut seen = HashSet::new();
    let mut overrides = Vec::new();

    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        for directory in ["overrides", "client-overrides"] {
            let prefix = if root_prefix.is_empty() {
                format!("{directory}/")
            } else {
                format!("{root_prefix}/{directory}/")
            };
            let Some(relative) = entry.name.strip_prefix(&prefix) else {
                continue;
            };

            validate_relative_path(relative, "overrides 路径", false)?;
            if !seen.insert(relative.to_lowercase()) {
                bail!("overrides 包含大小写冲突或重复路径：{relative}");
            }
            overrides.push(InstallableOverride {
                archive_name: entry.name.clone(),
                relative_path: relative.to_string(),
                size: entry.size,
            });
            break;
        }
    }

    Ok(overrides)
}

fn safe_destination(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut segments = Vec::new();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(segment) = component else {
            bail!("安装路径不是安全的相对路径：{relative}");
        };
        segments.push(segment.to_os_string());
    }
    if segments.is_empty() {
        bail!("安装路径为空");
    }

    let mut destination = root.to_path_buf();
    for (index, segment) in segments.iter().enumerate() {
        destination.push(segment);
        if index + 1 == segments.len() {
            break;
        }
        match fs::symlink_metadata(&destination) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    bail!("安装路径包含符号链接：{}", destination.display());
                }
                if !metadata.is_dir() {
                    bail!("安装路径中的父级不是目录：{}", destination.display());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&destination)
                    .with_context(|| format!("创建安装目录 {} 失败", destination.display()))?;
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("检查安装路径 {} 失败", destination.display()));
            }
        }
    }

    match fs::symlink_metadata(&destination) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("安装目标是符号链接：{}", destination.display());
        }
        Ok(metadata) if metadata.is_dir() => {
            bail!("安装目标是目录：{}", destination.display());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("检查安装目标 {} 失败", destination.display()));
        }
    }

    Ok(destination)
}

static OVERRIDE_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_override_atomic<R: Read>(entry: R, destination: &Path, expected_size: u64) -> Result<()> {
    let parent = destination
        .parent()
        .with_context(|| format!("安装目标没有父目录：{}", destination.display()))?;
    let file_name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("override");
    let sequence = OVERRIDE_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{file_name}.mossbridge-{}-{sequence}.part",
        std::process::id()
    ));

    let result = (|| -> Result<()> {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .with_context(|| format!("创建临时文件 {} 失败", temporary.display()))?;
        let limit = expected_size
            .checked_add(1)
            .context("overrides 文件大小溢出")?;
        let mut limited = entry.take(limit);
        let written = std::io::copy(&mut limited, &mut output)
            .with_context(|| format!("解压 overrides 文件 {} 失败", destination.display()))?;
        if written != expected_size {
            bail!(
                "overrides 文件 {} 大小不一致：期望 {expected_size}，实际 {written}",
                destination.display()
            );
        }
        output.flush()?;
        if destination.exists() {
            fs::remove_file(destination)
                .with_context(|| format!("替换 overrides 文件 {} 失败", destination.display()))?;
        }
        fs::rename(&temporary, destination).with_context(|| {
            format!(
                "移动 overrides 文件 {} 到 {} 失败",
                temporary.display(),
                destination.display()
            )
        })?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{
        FileSide, LoaderKind, PackFormat, inspect_pack, install_pack, validate_relative_path,
    };
    use serde_json::{Value, json};
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn temporary_pack(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "mossbridge-{label}-{}-{unique}.mrpack",
            std::process::id()
        ))
    }

    fn temporary_game_root(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "mossbridge-game-{label}-{}-{unique}",
            std::process::id()
        ))
    }

    fn write_pack(path: &Path, manifest: &Value, extra_files: &[(&str, &[u8])]) {
        let file = File::create(path).expect("create test pack");
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        writer
            .start_file("modrinth.index.json", options)
            .expect("start manifest");
        writer
            .write_all(
                serde_json::to_string_pretty(manifest)
                    .expect("serialize manifest")
                    .as_bytes(),
            )
            .expect("write manifest");

        for (name, contents) in extra_files {
            writer.start_file(*name, options).expect("start extra file");
            writer.write_all(contents).expect("write extra file");
        }

        writer.finish().expect("finish test pack");
    }

    fn push_u16(bytes: &mut Vec<u8>, value: u16) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn write_duplicate_name_archive(path: &Path) {
        let name = b"modrinth.index.json";
        let mut archive = Vec::new();
        let mut central_directory = Vec::new();

        for _ in 0..2 {
            let local_offset = archive.len() as u32;
            push_u32(&mut archive, 0x0403_4b50);
            push_u16(&mut archive, 20);
            push_u16(&mut archive, 0);
            push_u16(&mut archive, 0);
            push_u16(&mut archive, 0);
            push_u16(&mut archive, 0);
            push_u32(&mut archive, 0);
            push_u32(&mut archive, 0);
            push_u32(&mut archive, 0);
            push_u16(&mut archive, name.len() as u16);
            push_u16(&mut archive, 0);
            archive.extend_from_slice(name);

            push_u32(&mut central_directory, 0x0201_4b50);
            push_u16(&mut central_directory, 20);
            push_u16(&mut central_directory, 20);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u32(&mut central_directory, 0);
            push_u32(&mut central_directory, 0);
            push_u32(&mut central_directory, 0);
            push_u16(&mut central_directory, name.len() as u16);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u16(&mut central_directory, 0);
            push_u32(&mut central_directory, 0);
            push_u32(&mut central_directory, local_offset);
            central_directory.extend_from_slice(name);
        }

        let central_offset = archive.len() as u32;
        let central_size = central_directory.len() as u32;
        archive.extend_from_slice(&central_directory);
        push_u32(&mut archive, 0x0605_4b50);
        push_u16(&mut archive, 0);
        push_u16(&mut archive, 0);
        push_u16(&mut archive, 2);
        push_u16(&mut archive, 2);
        push_u32(&mut archive, central_size);
        push_u32(&mut archive, central_offset);
        push_u16(&mut archive, 0);

        fs::write(path, archive).expect("write duplicate-name test pack");
    }

    fn minimal_manifest() -> Value {
        json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "1.0.0",
            "name": "Test Pack",
            "files": [
                {
                    "path": "mods/example.jar",
                    "hashes": {
                        "sha1": "0123456789abcdef0123456789abcdef01234567",
                        "sha512": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    },
                    "downloads": ["https://example.com/example.jar"],
                    "fileSize": 1234,
                    "env": {
                        "client": "required",
                        "server": "unsupported"
                    }
                }
            ],
            "dependencies": {
                "minecraft": "1.21.1",
                "neoforge": "21.1.268"
            }
        })
    }

    fn install_manifest() -> Value {
        let mut manifest = minimal_manifest();
        manifest["files"] = json!([]);
        manifest
    }

    #[test]
    fn recognizes_modrinth_manifest_and_overrides() {
        let path = temporary_pack("valid");
        write_pack(
            &path,
            &minimal_manifest(),
            &[("overrides/config/example.toml", b"enabled = true")],
        );

        let descriptor = inspect_pack(&path).expect("recognize pack");

        assert_eq!(descriptor.format, PackFormat::Modrinth);
        assert_eq!(descriptor.name, "Test Pack");
        assert_eq!(descriptor.game_version.as_deref(), Some("1.21.1"));
        let loader = descriptor.loader.expect("loader");
        assert_eq!(loader.kind, LoaderKind::NeoForge);
        assert_eq!(loader.version, "21.1.268");
        assert_eq!(descriptor.files.len(), 1);
        assert_eq!(descriptor.files[0].side, FileSide::Client);
        assert_eq!(descriptor.overrides.len(), 1);
        assert_eq!(descriptor.overrides[0].path, "config/example.toml");
        assert!(descriptor.warnings.is_empty());

        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn recognizes_pack_wrapped_in_a_single_top_level_directory() {
        let path = temporary_pack("wrapped");
        let file = File::create(&path).expect("create test pack");
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        writer
            .start_file("Wrapped/modrinth.index.json", options)
            .expect("start manifest");
        writer
            .write_all(
                serde_json::to_string(&minimal_manifest())
                    .expect("serialize manifest")
                    .as_bytes(),
            )
            .expect("write manifest");
        writer
            .start_file("Wrapped/overrides/config/example.toml", options)
            .expect("start override");
        writer.write_all(b"enabled = true").expect("write override");
        writer.finish().expect("finish test pack");

        let descriptor = inspect_pack(&path).expect("recognize wrapped pack");

        assert_eq!(descriptor.overrides.len(), 1);
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_manifest_paths_that_escape_the_game_directory() {
        let path = temporary_pack("unsafe");
        let mut manifest = minimal_manifest();
        manifest["files"][0]["path"] = json!("../outside.jar");
        write_pack(&path, &manifest, &[]);

        let error = inspect_pack(&path).expect_err("reject unsafe path");

        assert!(format!("{error:#}").contains("非法路径段"));
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_unsafe_archive_entries_even_when_the_manifest_is_valid() {
        let path = temporary_pack("unsafe-entry");
        write_pack(&path, &minimal_manifest(), &[("../escape.txt", b"nope")]);

        let error = inspect_pack(&path).expect_err("reject unsafe archive entry");

        assert!(format!("{error:#}").contains("非法路径段"));
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_case_insensitive_duplicate_file_paths() {
        let path = temporary_pack("duplicate");
        let mut manifest = minimal_manifest();
        let mut second = manifest["files"][0].clone();
        second["path"] = json!("mods/EXAMPLE.jar");
        manifest["files"]
            .as_array_mut()
            .expect("files array")
            .push(second);
        write_pack(&path, &manifest, &[]);

        let error = inspect_pack(&path).expect_err("reject duplicate paths");

        assert!(format!("{error:#}").contains("重复的文件路径"));
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_duplicate_names_in_the_raw_central_directory() {
        let path = temporary_pack("raw-duplicate");
        write_duplicate_name_archive(&path);

        let error = inspect_pack(&path).expect_err("reject duplicate central directory names");

        assert!(format!("{error:#}").contains("重复或大小写冲突条目"));
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_archives_without_a_modrinth_manifest() {
        let path = temporary_pack("missing");
        let file = File::create(&path).expect("create test pack");
        let mut writer = ZipWriter::new(file);
        writer
            .start_file(
                "mods/example.jar",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .expect("start file");
        writer.write_all(b"not a mod").expect("write file");
        writer.finish().expect("finish test pack");

        let error = inspect_pack(&path).expect_err("reject missing manifest");

        assert!(format!("{error:#}").contains("modrinth.index.json"));
        fs::remove_file(path).expect("remove test pack");
    }

    #[test]
    fn rejects_windows_incompatible_manifest_paths() {
        for path in [
            "mods/example.jar/",
            "mods/bad?.jar",
            "mods/bad|name.jar",
            "mods/COM1.txt",
            "mods/COM¹.txt",
        ] {
            assert!(
                validate_relative_path(path, "清单文件路径", false).is_err(),
                "{path} should be rejected"
            );
        }

        assert!(validate_relative_path("overrides/config/", "压缩包条目", true).is_ok());
    }

    #[test]
    fn saturates_total_download_size_instead_of_panicking() {
        let descriptor = super::PackDescriptor {
            format: PackFormat::Modrinth,
            name: "Overflow".to_string(),
            version: "1.0.0".to_string(),
            game_version: None,
            loader: None,
            files: vec![
                super::PackFile {
                    path: "mods/one.jar".to_string(),
                    side: FileSide::Both,
                    size: u64::MAX,
                    sha1: None,
                    sha512: None,
                    downloads: vec!["https://example.com/one.jar".to_string()],
                },
                super::PackFile {
                    path: "mods/two.jar".to_string(),
                    side: FileSide::Both,
                    size: 1,
                    sha1: None,
                    sha512: None,
                    downloads: vec!["https://example.com/two.jar".to_string()],
                },
            ],
            overrides: Vec::new(),
            confidence: 1.0,
            evidence: Vec::new(),
            missing: Vec::new(),
            warnings: Vec::new(),
        };

        assert_eq!(descriptor.total_download_bytes(), u64::MAX);
    }

    #[test]
    fn installs_client_overrides_and_reports_progress() {
        let pack = temporary_pack("install-overrides");
        let game_root = temporary_game_root("install-overrides");
        write_pack(
            &pack,
            &install_manifest(),
            &[
                ("overrides/config/example.toml", b"enabled = true"),
                ("client-overrides/resourcepacks/client.zip", b"pack"),
            ],
        );
        let mut progress = Vec::new();

        let report = install_pack(&pack, &game_root, |entry| {
            progress.push(entry.path.to_string());
        })
        .expect("install pack");

        assert_eq!(report.installed_files, 0);
        assert_eq!(report.skipped_files, 0);
        assert_eq!(report.override_files, 2);
        assert_eq!(progress.len(), 2);
        assert_eq!(
            fs::read_to_string(game_root.join("config/example.toml"))
                .expect("read installed override"),
            "enabled = true"
        );
        assert!(game_root.join("resourcepacks/client.zip").is_file());

        fs::remove_file(pack).expect("remove test pack");
        fs::remove_dir_all(game_root).expect("remove game root");
    }

    #[test]
    fn installs_wrapped_pack_and_skips_server_overrides() {
        let pack = temporary_pack("install-wrapped");
        let game_root = temporary_game_root("install-wrapped");
        let file = File::create(&pack).expect("create test pack");
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        writer
            .start_file("Wrapped/modrinth.index.json", options)
            .expect("start manifest");
        writer
            .write_all(
                serde_json::to_string(&install_manifest())
                    .expect("serialize manifest")
                    .as_bytes(),
            )
            .expect("write manifest");
        writer
            .start_file("Wrapped/overrides/config/example.toml", options)
            .expect("start override");
        writer.write_all(b"enabled = true").expect("write override");
        writer
            .start_file("Wrapped/server-overrides/secret.toml", options)
            .expect("start server override");
        writer
            .write_all(b"server only")
            .expect("write server override");
        writer.finish().expect("finish test pack");

        let report = install_pack(&pack, &game_root, |_| {}).expect("install wrapped pack");

        assert_eq!(report.override_files, 1);
        assert!(game_root.join("config/example.toml").is_file());
        assert!(!game_root.join("secret.toml").exists());

        fs::remove_file(pack).expect("remove test pack");
        fs::remove_dir_all(game_root).expect("remove game root");
    }

    #[test]
    fn rejects_unsafe_override_paths_without_writing_outside_the_game_root() {
        let pack = temporary_pack("install-unsafe");
        let game_root = temporary_game_root("install-unsafe");
        write_pack(
            &pack,
            &install_manifest(),
            &[("overrides/../escape.txt", b"nope")],
        );

        let error = install_pack(&pack, &game_root, |_| {}).expect_err("reject unsafe override");

        assert!(format!("{error:#}").contains("非法路径段"));
        assert!(!game_root.join("escape.txt").exists());
        assert!(
            !game_root
                .parent()
                .expect("parent")
                .join("escape.txt")
                .exists()
        );

        fs::remove_file(pack).expect("remove test pack");
        if game_root.exists() {
            fs::remove_dir_all(game_root).expect("remove game root");
        }
    }

    #[test]
    fn rejects_remote_files_without_a_cryptographic_hash() {
        let pack = temporary_pack("install-no-hash");
        let game_root = temporary_game_root("install-no-hash");
        let mut manifest = minimal_manifest();
        manifest["files"][0]["hashes"] = json!({});
        write_pack(&pack, &manifest, &[]);

        let error = install_pack(&pack, &game_root, |_| {}).expect_err("reject unhashed file");

        assert!(format!("{error:#}").contains("缺少 SHA-1/SHA-512"));

        fs::remove_file(pack).expect("remove test pack");
        if game_root.exists() {
            fs::remove_dir_all(game_root).expect("remove game root");
        }
    }

    #[test]
    fn rejects_paths_that_are_both_files_and_directories() {
        let pack = temporary_pack("install-path-collision");
        let game_root = temporary_game_root("install-path-collision");
        write_pack(
            &pack,
            &minimal_manifest(),
            &[("overrides/mods/example.jar/nested.toml", b"collision")],
        );

        let error = install_pack(&pack, &game_root, |_| {}).expect_err("reject path collision");

        assert!(format!("{error:#}").contains("同时作为文件和目录"));

        fs::remove_file(pack).expect("remove test pack");
        if game_root.exists() {
            fs::remove_dir_all(game_root).expect("remove game root");
        }
    }

    #[test]
    fn reports_empty_installation_without_remote_or_override_files() {
        let pack = temporary_pack("install-empty");
        let game_root = temporary_game_root("install-empty");
        write_pack(&pack, &install_manifest(), &[]);

        let report = install_pack(&pack, &game_root, |_| {}).expect("install empty pack");

        assert_eq!(report, super::PackInstallReport::default());
        assert!(game_root.is_dir());

        fs::remove_file(pack).expect("remove test pack");
        fs::remove_dir_all(game_root).expect("remove game root");
    }
}
