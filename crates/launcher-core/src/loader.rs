use crate::http;
use crate::paths::GamePaths;
use crate::version::{InstalledVersion, install_version, prepare_local_version};
use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde_json::json;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases";
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug)]
pub struct LoaderInstallProgress {
    pub stage: &'static str,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct LoaderInstallResult {
    pub version: InstalledVersion,
    pub loader_id: String,
    pub installer_sha256: Option<String>,
    pub reused: bool,
}

pub fn install_neoforge<F>(
    client: &Client,
    paths: &GamePaths,
    minecraft_version: &str,
    loader_version: &str,
    java: &Path,
    mut progress: F,
) -> Result<LoaderInstallResult>
where
    F: FnMut(LoaderInstallProgress),
{
    validate_version_component(minecraft_version, "Minecraft 版本")?;
    validate_version_component(loader_version, "NeoForge 版本")?;
    if !java.is_file() {
        bail!("Java 可执行文件不存在：{}", java.display());
    }

    let loader_id = format!("neoforge-{loader_version}");
    let version_json = paths.version_json(&loader_id);
    let patched_client = paths
        .libraries_dir()
        .join("net/neoforged/neoforge")
        .join(loader_version)
        .join(format!("neoforge-{loader_version}-client.jar"));

    if version_json.is_file() && patched_client.is_file() {
        progress(LoaderInstallProgress {
            stage: "preparing",
            message: format!("NeoForge {loader_version} 已安装，正在校验运行库"),
        });
        let version = prepare_local_version(client, paths, &loader_id)?;
        return Ok(LoaderInstallResult {
            version,
            loader_id,
            installer_sha256: None,
            reused: true,
        });
    }

    progress(LoaderInstallProgress {
        stage: "checking",
        message: format!("正在准备 Minecraft {minecraft_version} 原版文件"),
    });
    install_version(client, paths, minecraft_version)?;

    let installer_url = format!(
        "{NEOFORGE_MAVEN}/net/neoforged/neoforge/{loader_version}/neoforge-{loader_version}-installer.jar"
    );
    let installer_dir = paths
        .root
        .join("downloads")
        .join("loaders")
        .join("neoforge")
        .join(loader_version);
    fs::create_dir_all(&installer_dir)
        .with_context(|| format!("创建加载器下载目录 {} 失败", installer_dir.display()))?;
    let installer_path = installer_dir.join(format!("neoforge-{loader_version}-installer.jar"));

    progress(LoaderInstallProgress {
        stage: "downloading",
        message: format!("正在获取 NeoForge {loader_version} 安装器校验值"),
    });
    let expected_sha256 = fetch_sha256(client, &installer_url)?;
    progress(LoaderInstallProgress {
        stage: "downloading",
        message: format!("正在下载 NeoForge {loader_version} 安装器"),
    });
    http::download_if_needed_sha256(
        client,
        &installer_url,
        &installer_path,
        Some(&expected_sha256),
        None,
    )?;
    let installer_sha256 = http::sha256_file(&installer_path)?;
    if !installer_sha256.eq_ignore_ascii_case(&expected_sha256) {
        bail!("NeoForge 安装器 SHA-256 校验失败");
    }

    ensure_launcher_profiles(&paths.root)?;

    let log_path = paths
        .root
        .join("logs")
        .join("loaders")
        .join(format!("neoforge-{loader_version}-install.log"));
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建加载器日志目录 {} 失败", parent.display()))?;
    }
    let log = File::create(&log_path)
        .with_context(|| format!("创建加载器日志 {} 失败", log_path.display()))?;
    let stderr = log.try_clone().context("复制加载器日志句柄失败")?;

    progress(LoaderInstallProgress {
        stage: "installing",
        message: format!("正在安装 NeoForge {loader_version}，首次安装需要下载运行库"),
    });

    let mut command = Command::new(java);
    command
        .arg("-Djava.awt.headless=true")
        .args(java_proxy_arguments())
        .arg("-jar")
        .arg(&installer_path)
        .arg("--installClient")
        .arg(&paths.root)
        .current_dir(&paths.root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr));
    hide_console_window(&mut command);

    let mut child = command
        .spawn()
        .with_context(|| format!("启动 NeoForge 安装器 {} 失败", java.display()))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().context("查询 NeoForge 安装器状态失败")? {
            break status;
        }
        if started.elapsed() > INSTALLER_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("NeoForge 安装超时。日志：{}", log_path.display());
        }
        thread::sleep(Duration::from_millis(500));
    };

    if !status.success() {
        let tail = read_log_tail(&log_path, 16 * 1024).unwrap_or_default();
        bail!(
            "NeoForge 安装器退出码 {}。日志：{}\n{}",
            status.code().unwrap_or(-1),
            log_path.display(),
            tail
        );
    }
    if !version_json.is_file() || !patched_client.is_file() {
        let tail = read_log_tail(&log_path, 16 * 1024).unwrap_or_default();
        bail!(
            "NeoForge 安装器未生成完整客户端文件。日志：{}\n{}",
            log_path.display(),
            tail
        );
    }

    progress(LoaderInstallProgress {
        stage: "preparing",
        message: "NeoForge 已安装，正在校验加载器运行库".to_string(),
    });
    let version = prepare_local_version(client, paths, &loader_id)?;
    Ok(LoaderInstallResult {
        version,
        loader_id,
        installer_sha256: Some(installer_sha256),
        reused: false,
    })
}

fn fetch_sha256(client: &Client, artifact_url: &str) -> Result<String> {
    let url = format!("{artifact_url}.sha256");
    let response = client
        .get(&url)
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP 状态异常：{url}"))?;
    let text = response.text().context("读取 NeoForge SHA-256 失败")?;
    let hash = text.trim().to_ascii_lowercase();
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("NeoForge 安装器 SHA-256 格式无效");
    }
    Ok(hash)
}

fn ensure_launcher_profiles(root: &Path) -> Result<()> {
    let path = root.join("launcher_profiles.json");
    if path.is_file() {
        let value: serde_json::Value = serde_json::from_reader(
            File::open(&path).with_context(|| format!("打开 {} 失败", path.display()))?,
        )
        .with_context(|| format!("{} 不是有效 JSON", path.display()))?;
        if !value.is_object() {
            bail!("{} 不是有效的启动器配置文件", path.display());
        }
        return Ok(());
    }

    let temporary = path.with_extension("json.tmp");
    let mut file =
        File::create(&temporary).with_context(|| format!("创建 {} 失败", temporary.display()))?;
    serde_json::to_writer_pretty(
        &mut file,
        &json!({
            "profiles": {},
            "settings": {},
            "version": 3
        }),
    )
    .context("写入 launcher_profiles.json 失败")?;
    file.write_all(b"\n")?;
    file.flush()?;
    fs::rename(&temporary, &path)
        .with_context(|| format!("移动 {} 到 {} 失败", temporary.display(), path.display()))?;
    Ok(())
}

fn java_proxy_arguments() -> Vec<String> {
    let Some(proxy) = http::configured_proxy() else {
        return Vec::new();
    };
    let Ok(proxy) = Url::parse(&proxy) else {
        return Vec::new();
    };
    if !matches!(proxy.scheme(), "http" | "https") {
        return Vec::new();
    }
    let Some(host) = proxy.host_str() else {
        return Vec::new();
    };
    let port = proxy.port_or_known_default().unwrap_or(8080);
    let mut arguments = vec![
        format!("-Dhttp.proxyHost={host}"),
        format!("-Dhttp.proxyPort={port}"),
        format!("-Dhttps.proxyHost={host}"),
        format!("-Dhttps.proxyPort={port}"),
    ];
    if !proxy.username().is_empty() {
        arguments.push(format!("-Dhttp.proxyUser={}", proxy.username()));
        arguments.push(format!("-Dhttps.proxyUser={}", proxy.username()));
    }
    arguments
}

fn read_log_tail(path: &Path, max_bytes: u64) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("打开 {} 失败", path.display()))?;
    let length = file.metadata()?.len();
    if length > max_bytes {
        file.seek(SeekFrom::End(-(max_bytes as i64)))?;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

fn validate_version_component(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'))
    {
        bail!("{label}格式无效：{value}");
    }
    Ok(())
}

#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}
