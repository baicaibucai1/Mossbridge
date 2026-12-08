use anyhow::{Context, Result, bail};
use reqwest::blocking::{Client, Response};
use sha1::{Digest, Sha1};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

pub fn client() -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent(format!(
            "{}/{}",
            crate::LAUNCHER_NAME,
            crate::LAUNCHER_VERSION
        ))
        .timeout(Duration::from_secs(120));

    if let Ok(proxy) =
        std::env::var("MOSSBRIDGE_PROXY").or_else(|_| std::env::var("MC_LAUNCHER_PROXY"))
    {
        builder = builder
            .proxy(reqwest::Proxy::all(&proxy).with_context(|| format!("invalid proxy {proxy}"))?);
    }

    builder.build().context("create HTTP client")
}

pub fn get_json<T: serde::de::DeserializeOwned>(client: &Client, url: &str) -> Result<T> {
    let response = client
        .get(url)
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?;
    response
        .json::<T>()
        .with_context(|| format!("parse JSON from {url}"))
}

pub fn sha1_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn download_if_needed(
    client: &Client,
    url: &str,
    destination: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> Result<bool> {
    if destination.is_file() {
        if let Some(expected) = expected_sha1 {
            if sha1_file(destination)?.eq_ignore_ascii_case(expected) {
                return Ok(false);
            }
        } else if let Some(expected) = expected_size {
            if fs::metadata(destination)?.len() == expected {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
    }

    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory {}", parent.display()))?;
    }

    let temp = temporary_path(destination);
    let mut last_error = None;

    for attempt in 1..=5 {
        match download_once(client, url, &temp, expected_sha1, expected_size) {
            Ok(()) => {
                if destination.exists() {
                    fs::remove_file(destination)
                        .with_context(|| format!("replace {}", destination.display()))?;
                }
                fs::rename(&temp, destination).with_context(|| {
                    format!(
                        "move downloaded file {} to {}",
                        temp.display(),
                        destination.display()
                    )
                })?;
                return Ok(true);
            }
            Err(error) => {
                let _ = fs::remove_file(&temp);
                last_error = Some(error);
                if attempt < 5 {
                    thread::sleep(Duration::from_millis(750 * attempt as u64));
                }
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("download failed")))
        .with_context(|| format!("download {url}"))
}

fn download_once(
    client: &Client,
    url: &str,
    destination: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> Result<()> {
    let mut response: Response = client
        .get(url)
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?;

    match (expected_size, response.content_length()) {
        (Some(expected), Some(actual)) if actual != expected => {
            bail!("content-length mismatch for {url}: expected {expected}, got {actual}");
        }
        _ => {}
    }

    let mut file = File::create(destination)
        .with_context(|| format!("create temporary file {}", destination.display()))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 64 * 1024];

    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])?;
    }
    file.flush()?;

    if let Some(expected) = expected_sha1 {
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            bail!(
                "SHA-1 mismatch for {url}: expected {}, got {}",
                expected,
                actual
            );
        }
    }

    if let Some(expected) = expected_size {
        let actual = fs::metadata(destination)?.len();
        if actual != expected {
            bail!(
                "size mismatch for {url}: expected {}, got {}",
                expected,
                actual
            );
        }
    }

    Ok(())
}

fn temporary_path(destination: &Path) -> PathBuf {
    let extension = destination
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("tmp");
    destination.with_extension(format!("part-{}-{}", std::process::id(), extension))
}
