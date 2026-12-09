use crate::http;
use crate::java::{JavaRuntime, inspect_java};
use anyhow::{Context, Result, bail};
use mossbridge_protocol::validate_relative_path;
use reqwest::blocking::Response;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;
use zip::ZipArchive;

const ADOPTIUM_ASSETS_API: &str = "https://api.adoptium.net/v3/assets/latest";
const TUNA_ADOPTIUM_MIRROR: &str = "https://mirrors.tuna.tsinghua.edu.cn/Adoptium";
const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 768 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 20_000;
const MAX_JAVA_SCAN_DEPTH: usize = 5;

#[derive(Debug, Deserialize)]
struct AdoptiumAsset {
    binary: AdoptiumBinary,
}

#[derive(Debug, Deserialize)]
struct AdoptiumBinary {
    os: String,
    architecture: String,
    image_type: String,
    package: AdoptiumPackage,
}

#[derive(Debug, Deserialize)]
struct AdoptiumPackage {
    name: String,
    link: String,
    size: u64,
    checksum: Option<String>,
}

pub fn install_temurin_jre<F>(
    install_root: &Path,
    major: u32,
    mut progress: F,
) -> Result<JavaRuntime>
where
    F: FnMut(u64, u64),
{
    if !cfg!(all(windows, target_arch = "x86_64")) {
        bail!("automatic Java installation is currently supported on Windows x64 only");
    }

    let runtime_root = install_root.join("runtime");
    fs::create_dir_all(&runtime_root)
        .with_context(|| format!("create Java runtime directory {}", runtime_root.display()))?;
    let destination = runtime_root.join(format!("temurin-{major}"));
    let destination_java = destination.join("bin").join(java_executable());
    if let Ok(runtime) = inspect_java(&destination_java)
        && runtime.major >= major
    {
        return Ok(runtime);
    }

    let client = http::client_with_timeout(Duration::from_secs(30 * 60))?;
    let asset = fetch_latest_asset(&client, major)?;
    let checksum = asset
        .binary
        .package
        .checksum
        .as_deref()
        .context("Adoptium did not return a SHA-256 checksum")?;
    validate_sha256(checksum)?;
    if asset.binary.package.size == 0 || asset.binary.package.size > MAX_ARCHIVE_BYTES {
        bail!(
            "Adoptium Java archive size is outside the supported range: {} bytes",
            asset.binary.package.size
        );
    }
    let download_urls = download_urls(&asset.binary.package, major)?;

    let unique = unique_suffix();
    let archive = runtime_root.join(format!(".temurin-{major}-{unique}.zip"));
    let staging = runtime_root.join(format!(".temurin-{major}-extract-{unique}"));
    let download_result = download_archive(
        &client,
        &asset.binary.package,
        &download_urls,
        checksum,
        &archive,
        &mut progress,
    );
    if let Err(error) = download_result {
        let _ = fs::remove_file(&archive);
        return Err(error);
    }

    let install_result = (|| -> Result<JavaRuntime> {
        fs::create_dir_all(&staging)
            .with_context(|| format!("create Java extraction directory {}", staging.display()))?;
        extract_archive(&archive, &staging)?;
        let java_home = unique_java_home(&staging, major)?;
        replace_runtime(&java_home, &destination, major)?;
        let runtime = inspect_java(&destination.join("bin").join(java_executable()))
            .context("verify installed Java runtime")?;
        if runtime.major < major {
            bail!(
                "installed Java runtime is too old: Java {} (need {major}+)",
                runtime.major
            );
        }
        Ok(runtime)
    })();

    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir_all(&staging);
    install_result
}

fn fetch_latest_asset(client: &reqwest::blocking::Client, major: u32) -> Result<AdoptiumAsset> {
    let url = format!("{ADOPTIUM_ASSETS_API}/{major}/hotspot");
    let assets = client
        .get(&url)
        .query(&[
            ("architecture", "x64"),
            ("image_type", "jre"),
            ("os", "windows"),
            ("vendor", "eclipse"),
        ])
        .send()
        .with_context(|| format!("request Adoptium Java metadata from {url}"))?
        .error_for_status()
        .context("Adoptium Java metadata request failed")?
        .json::<Vec<AdoptiumAsset>>()
        .context("parse Adoptium Java metadata")?;

    assets
        .into_iter()
        .find(|asset| {
            asset.binary.os == "windows"
                && asset.binary.architecture == "x64"
                && asset.binary.image_type == "jre"
                && asset
                    .binary
                    .package
                    .name
                    .to_ascii_lowercase()
                    .ends_with(".zip")
        })
        .context("Adoptium did not return a Windows x64 JRE zip")
}

fn download_urls(package: &AdoptiumPackage, major: u32) -> Result<Vec<String>> {
    if package.name.contains(['/', '\\']) {
        bail!("Adoptium returned an invalid Java archive name");
    }
    let official =
        Url::parse(&package.link).context("Adoptium returned an invalid Java archive URL")?;
    if official.scheme() != "https" {
        bail!("Adoptium returned a non-HTTPS Java archive URL");
    }

    let mirror = format!(
        "{TUNA_ADOPTIUM_MIRROR}/{major}/jre/x64/windows/{}",
        package.name
    );
    Ok(vec![mirror, official.to_string()])
}

fn download_archive<F>(
    client: &reqwest::blocking::Client,
    package: &AdoptiumPackage,
    urls: &[String],
    expected_sha256: &str,
    destination: &Path,
    progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let mut last_error = None;
    for url in urls {
        match download_archive_from(client, package, url, expected_sha256, destination, progress) {
            Ok(()) => return Ok(()),
            Err(error) => {
                let _ = fs::remove_file(destination);
                last_error = Some(error);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no Java archive download source available")))
        .with_context(|| format!("download Java runtime from {}", urls.join(", ")))
}

fn download_archive_from<F>(
    client: &reqwest::blocking::Client,
    package: &AdoptiumPackage,
    url: &str,
    expected_sha256: &str,
    destination: &Path,
    progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let mut response = client
        .get(url)
        .send()
        .with_context(|| format!("download Java runtime from {url}"))?
        .error_for_status()
        .context("Java runtime download failed")?;
    if response.url().scheme() != "https" {
        bail!("Java runtime download redirected to a non-HTTPS URL");
    }
    if let Some(length) = response.content_length()
        && length != package.size
    {
        bail!(
            "Java runtime size does not match Adoptium metadata: metadata {} bytes, response {length} bytes",
            package.size
        );
    }

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .with_context(|| format!("create Java archive {}", destination.display()))?;
    stream_archive(
        &mut response,
        &mut file,
        package.size,
        expected_sha256,
        progress,
    )?;
    file.flush()
        .with_context(|| format!("flush Java archive {}", destination.display()))?;
    file.sync_all()
        .with_context(|| format!("sync Java archive {}", destination.display()))?;
    Ok(())
}

fn stream_archive<F>(
    response: &mut Response,
    file: &mut File,
    expected_size: u64,
    expected_sha256: &str,
    progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let mut hasher = Sha256::new();
    let mut written = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    progress(0, expected_size);
    loop {
        let read = response
            .read(&mut buffer)
            .context("read Java runtime archive")?;
        if read == 0 {
            break;
        }
        written = written
            .checked_add(read as u64)
            .context("Java runtime archive size overflow")?;
        if written > expected_size || written > MAX_ARCHIVE_BYTES {
            bail!("Java runtime archive exceeds the expected size");
        }
        file.write_all(&buffer[..read])
            .context("write Java runtime archive")?;
        hasher.update(&buffer[..read]);
        progress(written, expected_size);
    }
    if written != expected_size {
        bail!("Java runtime size mismatch: expected {expected_size}, downloaded {written}");
    }
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        bail!("Java runtime SHA-256 mismatch");
    }
    Ok(())
}

fn extract_archive(archive_path: &Path, destination: &Path) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("open Java archive {}", archive_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("read Java archive {}", archive_path.display()))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!("Java archive contains too many entries");
    }

    let mut total_bytes = 0_u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .with_context(|| format!("read Java archive entry {index}"))?;
        let name = entry.name().to_string();
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("Java archive contains a symbolic link: {name}");
        }
        validate_relative_path(&name, "Java archive entry", entry.is_dir())?;
        let output = destination.join(name.trim_end_matches('/'));
        if entry.is_dir() {
            fs::create_dir_all(&output)
                .with_context(|| format!("create Java directory {}", output.display()))?;
            continue;
        }

        let declared_size = entry.size();
        total_bytes = total_bytes
            .checked_add(declared_size)
            .context("Java archive extracted size overflow")?;
        if total_bytes > MAX_EXTRACTED_BYTES {
            bail!("Java archive exceeds the extracted size limit");
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create Java directory {}", parent.display()))?;
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)
            .with_context(|| format!("create Java file {}", output.display()))?;
        let limit = declared_size
            .checked_add(1)
            .context("Java archive entry size overflow")?;
        let copied = std::io::copy(&mut entry.take(limit), &mut file)
            .with_context(|| format!("extract Java file {}", output.display()))?;
        if copied != declared_size {
            bail!("Java archive entry size mismatch: {name}");
        }
        file.flush()
            .with_context(|| format!("flush Java file {}", output.display()))?;
    }
    Ok(())
}

fn unique_java_home(staging: &Path, minimum_major: u32) -> Result<PathBuf> {
    let mut homes = Vec::new();
    collect_java_homes(staging, 0, &mut homes)?;
    if homes.is_empty() {
        bail!("Java archive does not contain bin/{}", java_executable());
    }

    let mut matching = Vec::new();
    for home in homes {
        let java = home.join("bin").join(java_executable());
        if let Ok(runtime) = inspect_java(&java)
            && runtime.major >= minimum_major
        {
            matching.push(home);
        }
    }
    match matching.as_slice() {
        [] => bail!("Java archive does not contain a Java {minimum_major}+ runtime"),
        [home] => Ok(home.clone()),
        _ => bail!("Java archive contains multiple Java runtimes"),
    }
}

fn collect_java_homes(directory: &Path, depth: usize, homes: &mut Vec<PathBuf>) -> Result<()> {
    if depth > MAX_JAVA_SCAN_DEPTH {
        return Ok(());
    }
    if directory.join("bin").join(java_executable()).is_file() {
        homes.push(directory.to_path_buf());
        return Ok(());
    }

    let mut children = Vec::new();
    for entry in fs::read_dir(directory)
        .with_context(|| format!("read Java extraction directory {}", directory.display()))?
    {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            children.push(entry.path());
        }
    }
    children.sort();
    for child in children {
        collect_java_homes(&child, depth + 1, homes)?;
    }
    Ok(())
}

fn replace_runtime(java_home: &Path, destination: &Path, minimum_major: u32) -> Result<()> {
    let backup = destination.with_extension(format!("backup-{}", unique_suffix()));
    let had_existing = destination.exists();
    if had_existing {
        fs::rename(destination, &backup).with_context(|| {
            format!(
                "move existing Java runtime {} to {}",
                destination.display(),
                backup.display()
            )
        })?;
    }

    if let Err(error) = fs::rename(java_home, destination) {
        if had_existing {
            let _ = fs::rename(&backup, destination);
        }
        return Err(error)
            .with_context(|| format!("move Java runtime to {}", destination.display()));
    }

    if let Ok(runtime) = inspect_java(&destination.join("bin").join(java_executable()))
        && runtime.major >= minimum_major
    {
        let _ = fs::remove_dir_all(&backup);
        return Ok(());
    }

    let _ = fs::remove_dir_all(destination);
    if had_existing {
        let _ = fs::rename(&backup, destination);
    }
    bail!("installed Java runtime could not be verified")
}

fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("Adoptium returned an invalid SHA-256 checksum");
    }
    Ok(())
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}", std::process::id())
}

fn java_executable() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

#[cfg(test)]
mod tests {
    use super::{AdoptiumAsset, AdoptiumPackage, download_urls, extract_archive, validate_sha256};
    use serde_json::json;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn temporary_directory(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mossbridge-java-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn parses_adoptium_asset_metadata() {
        let asset: AdoptiumAsset = serde_json::from_value(json!({
            "release_name": "jdk-21.0.13.1+2",
            "binary": {
                "os": "windows",
                "architecture": "x64",
                "image_type": "jre",
                "package": {
                    "name": "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip",
                    "link": "https://example.com/java.zip",
                    "size": 49108427,
                    "checksum": "e15ee1e54a5a3b38027a09cedfa87bc3348d7dd3ce50866dd3d9671d7fffc6c1"
                }
            }
        }))
        .unwrap();

        assert_eq!(asset.binary.package.size, 49_108_427);
        assert!(asset.binary.package.name.ends_with(".zip"));
    }

    #[test]
    fn validates_sha256_metadata() {
        assert!(validate_sha256(&"a".repeat(64)).is_ok());
        assert!(validate_sha256("abc").is_err());
        assert!(validate_sha256(&"z".repeat(64)).is_err());
    }

    #[test]
    fn prefers_the_mirror_before_the_official_release() {
        let package = AdoptiumPackage {
            name: "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip".to_string(),
            link: "https://github.com/adoptium/temurin21-binaries/releases/download/test.zip"
                .to_string(),
            size: 49_108_427,
            checksum: Some("a".repeat(64)),
        };

        let urls = download_urls(&package, 21).unwrap();
        assert!(urls[0].starts_with("https://mirrors.tuna.tsinghua.edu.cn/Adoptium/21/"));
        assert!(urls[1].starts_with("https://github.com/"));
    }

    #[test]
    fn rejects_archive_path_traversal() {
        let root = temporary_directory("zip-slip");
        let archive_path = root.join("bad.zip");
        let file = File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("../escape.txt", options).unwrap();
        writer.write_all(b"nope").unwrap();
        writer.finish().unwrap();

        let staging = root.join("staging");
        fs::create_dir_all(&staging).unwrap();
        let error = extract_archive(&archive_path, &staging).expect_err("reject zip traversal");

        assert!(format!("{error:#}").contains("非法路径段"));
        assert!(!root.join("escape.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
