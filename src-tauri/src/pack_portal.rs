use crate::commands::{PackInspection, emit_stage, inspect_pack_for_display, pack_install_blocker};
use crate::instances::{CreateInstanceRequest, InstanceView};
use crate::{AppState, mark_idle, try_mark_busy};
use anyhow::{Context, Result, bail};
use launcher_core::{
    PackFormat, PackInstallOptions, configured_curseforge_api_key, install_pack_with_options,
};
use mossbridge_protocol::{PackCatalog, validate_pack_catalog};
use reqwest::blocking::{Client, Response};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, State};
use url::Url;

const CATALOG_TIMEOUT: Duration = Duration::from_secs(12);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_PACK_BYTES: u64 = 8 * 1024 * 1024 * 1024;
static DOWNLOAD_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPackDownload {
    path: String,
    inspection: PackInspection,
    server: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPackInstanceRequest {
    name: String,
    #[serde(default)]
    server: Option<String>,
    pack_path: String,
}

#[tauri::command]
pub async fn list_server_packs(
    base_url: String,
    access_key: String,
) -> Result<PackCatalog, String> {
    tauri::async_runtime::spawn_blocking(move || fetch_catalog(&base_url, &access_key))
        .await
        .map_err(|error| format!("服务器整合包目录任务失败: {error}"))?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn download_server_pack(
    base_url: String,
    access_key: String,
    pack_id: String,
) -> Result<ServerPackDownload, String> {
    tauri::async_runtime::spawn_blocking(move || download_pack(&base_url, &access_key, &pack_id))
        .await
        .map_err(|error| format!("服务器整合包下载任务失败: {error}"))?
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn install_pack_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    request: InstallPackInstanceRequest,
) -> Result<InstanceView, String> {
    let name = request.name.trim();
    let requested_server = request
        .server
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let pack_path = PathBuf::from(request.pack_path.trim());
    if name.is_empty() {
        return Err("实例名称为空".to_string());
    }
    if pack_path.as_os_str().is_empty() {
        return Err("整合包路径为空".to_string());
    }
    if !pack_path.is_file() {
        return Err(format!("整合包不存在：{}", pack_path.display()));
    }

    let inspect_path = pack_path.clone();
    let descriptor =
        tauri::async_runtime::spawn_blocking(move || launcher_core::inspect_pack(&inspect_path))
            .await
            .map_err(|error| format!("整合包识别任务失败: {error}"))?
            .map_err(|error| format!("整合包识别失败: {error:#}"))?;
    if let Some(reason) = pack_install_blocker(&descriptor) {
        return Err(reason);
    }
    let server = if requested_server.is_empty() {
        descriptor.server.clone()
    } else {
        Some(requested_server)
    }
    .ok_or_else(|| "整合包没有携带服务器地址，请手动填写".to_string())?;
    launcher_core::parse_server_address(&server)
        .map_err(|error| format!("服务器地址无效：{server}（{error}）"))?;
    let install_options = if descriptor.format == PackFormat::CurseForge {
        let api_key = configured_curseforge_api_key()
            .map_err(|error| format!("读取 CurseForge API key 失败: {error:#}"))?
            .ok_or_else(|| {
                "安装 CurseForge 整合包前，请先在设置中保存 CurseForge API key".to_string()
            })?;
        PackInstallOptions {
            curseforge_api_key: Some(api_key),
        }
    } else {
        PackInstallOptions::default()
    };

    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }

    let previous_active = match state.list_instances() {
        Ok(list) => list.active_id,
        Err(error) => {
            mark_idle(&state);
            return Err(format!("读取当前实例失败: {error:#}"));
        }
    };
    let created = match state.create_instance(&CreateInstanceRequest {
        name: name.to_string(),
        server: server.clone(),
        auto_join: descriptor.auto_join,
        minecraft_version: descriptor.game_version.clone(),
        loader: descriptor.loader.clone(),
    }) {
        Ok(instance) => instance,
        Err(error) => {
            mark_idle(&state);
            return Err(format!("创建实例失败: {error:#}"));
        }
    };
    let game_root = PathBuf::from(&created.game_root);
    let app_for_task = app.clone();
    let pack_for_task = pack_path.clone();
    let pack_format = descriptor.format;
    let install_options_for_task = install_options.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        emit_stage(&app_for_task, "preparing", "正在准备整合包安装目录", "info");
        fs::create_dir_all(&game_root)
            .with_context(|| format!("创建实例目录 {}", game_root.display()))?;
        if pack_format == PackFormat::CurseForge {
            emit_stage(
                &app_for_task,
                "checking",
                "正在通过 CurseForge API 解析文件清单",
                "info",
            );
        }
        let report = install_pack_with_options(
            &pack_for_task,
            &game_root,
            &install_options_for_task,
            |progress| {
                emit_stage(
                    &app_for_task,
                    "downloading",
                    format!(
                        "正在安装整合包 {}/{}：{}",
                        progress.current, progress.total, progress.path
                    ),
                    "info",
                );
            },
        )?;
        emit_stage(
            &app_for_task,
            "preparing",
            format!(
                "整合包安装完成：{} 个文件，{} 个覆盖文件",
                report.installed_files + report.skipped_files,
                report.override_files
            ),
            "success",
        );
        log::info!(
            "installed modpack {} into {}: installed={}, skipped={}, overrides={}, bytes={}",
            pack_for_task.display(),
            game_root.display(),
            report.installed_files,
            report.skipped_files,
            report.override_files,
            report.downloaded_bytes
        );
        Ok(())
    })
    .await;

    match result {
        Ok(Ok(())) => {
            mark_idle(&state);
            Ok(created)
        }
        Ok(Err(error)) => {
            rollback_instance(&state, &created, &previous_active);
            mark_idle(&state);
            Err(format!("整合包安装失败: {error:#}"))
        }
        Err(error) => {
            rollback_instance(&state, &created, &previous_active);
            mark_idle(&state);
            Err(format!("整合包安装任务失败: {error}"))
        }
    }
}

fn rollback_instance(state: &AppState, created: &InstanceView, previous_active: &str) {
    if let Err(error) = state.remove_instance(&created.id, previous_active) {
        log::error!(
            "could not roll back instance {} after pack install failure: {error:#}",
            created.id
        );
    }
}

fn fetch_catalog(base_url: &str, access_key: &str) -> Result<PackCatalog> {
    let mut base = normalize_base_url(base_url)?;
    let catalog_url = base.join("v1/packs").context("构造整合包目录地址失败")?;
    let client = portal_client(CATALOG_TIMEOUT)?;
    let response = send_authorized(&client, catalog_url.clone(), access_key)?;
    let final_url = response.url().clone();
    if final_url.origin() != catalog_url.origin() {
        bail!("服务器 CLI 返回了跨域地址，已拒绝");
    }
    let mut catalog = response
        .json::<PackCatalog>()
        .context("解析服务器整合包目录失败")?;
    validate_pack_catalog(&catalog, final_url.as_str())
        .context("服务器整合包目录未通过安全校验")?;
    for pack in &mut catalog.packs {
        let download = final_url
            .join(&pack.download_url)
            .with_context(|| format!("解析整合包下载地址失败：{}", pack.file_name))?;
        if download.origin() != final_url.origin() {
            bail!("整合包下载地址指向了其他站点，已拒绝");
        }
        pack.download_url = download.to_string();
    }
    base.set_query(None);
    Ok(catalog)
}

fn download_pack(base_url: &str, access_key: &str, pack_id: &str) -> Result<ServerPackDownload> {
    let pack_id = pack_id.trim();
    if pack_id.is_empty() {
        bail!("整合包 ID 为空");
    }
    let catalog = fetch_catalog(base_url, access_key)?;
    let pack = catalog
        .packs
        .iter()
        .find(|pack| pack.id.eq_ignore_ascii_case(pack_id))
        .with_context(|| format!("服务器上没有找到整合包：{pack_id}"))?;

    let directory = std::env::temp_dir().join("Mossbridge").join("packs");
    fs::create_dir_all(&directory)
        .with_context(|| format!("创建整合包缓存目录 {}", directory.display()))?;
    let prefix = pack.sha256.get(..16).unwrap_or(&pack.sha256);
    let destination = directory.join(format!("{prefix}-{}", pack.file_name));

    if destination.is_file() && file_matches(&destination, pack.size, &pack.sha256).unwrap_or(false)
    {
        let inspection = inspect_pack_for_display(&destination)?;
        let server = catalog.server.clone().or(inspection.server.clone());
        return Ok(ServerPackDownload {
            path: destination.to_string_lossy().into_owned(),
            inspection,
            server,
        });
    }

    let client = portal_client(DOWNLOAD_TIMEOUT)?;
    let download_url = Url::parse(&pack.download_url).context("整合包下载地址无效")?;
    let response = send_authorized(&client, download_url.clone(), access_key)?;
    if response.url().origin() != download_url.origin() {
        bail!("整合包下载重定向到了其他站点，已拒绝");
    }
    if let Some(length) = response.content_length()
        && length != pack.size
    {
        bail!(
            "整合包大小与目录声明不一致：目录 {} 字节，服务器 {length} 字节",
            pack.size
        );
    }

    let sequence = DOWNLOAD_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = destination.with_extension(format!("part-{}-{sequence}", std::process::id()));
    let _ = fs::remove_file(&temp);
    let mut response = response;
    let mut file =
        File::create(&temp).with_context(|| format!("创建临时整合包 {}", temp.display()))?;
    let mut hasher = Sha256::new();
    let mut written = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = response
            .read(&mut buffer)
            .context("读取服务器整合包数据失败")?;
        if read == 0 {
            break;
        }
        written = written.checked_add(read as u64).context("整合包大小溢出")?;
        if written > pack.size || written > MAX_PACK_BYTES {
            let _ = fs::remove_file(&temp);
            bail!("整合包超过目录声明大小或 8 GiB 上限");
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .context("写入临时整合包失败")?;
    }
    file.flush().context("刷新临时整合包失败")?;
    drop(file);

    if written != pack.size {
        let _ = fs::remove_file(&temp);
        bail!(
            "整合包大小不匹配：目录 {} 字节，下载 {written} 字节",
            pack.size
        );
    }
    let digest = hex::encode(hasher.finalize());
    if !digest.eq_ignore_ascii_case(&pack.sha256) {
        let _ = fs::remove_file(&temp);
        bail!("整合包 SHA-256 校验失败");
    }
    if destination.exists() {
        fs::remove_file(&destination)
            .with_context(|| format!("替换已缓存整合包 {}", destination.display()))?;
    }
    fs::rename(&temp, &destination)
        .with_context(|| format!("保存整合包到 {}", destination.display()))?;

    let inspection = inspect_pack_for_display(&destination)?;
    let server = catalog.server.clone().or(inspection.server.clone());
    Ok(ServerPackDownload {
        path: destination.to_string_lossy().into_owned(),
        inspection,
        server,
    })
}

fn normalize_base_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.is_empty() {
        bail!("服务器 CLI 地址为空");
    }
    let candidate = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let mut url = Url::parse(&candidate).context("服务器 CLI 地址无效")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("服务器 CLI 地址必须是 http:// 或 https:// 地址");
    }
    let authority_has_credentials = url
        .as_str()
        .split('/')
        .nth(2)
        .is_some_and(|authority| authority.contains('@'));
    if !url.username().is_empty() || authority_has_credentials {
        bail!("服务器 CLI 地址不能包含账号或密钥");
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/');
    url.set_path(&format!("{path}/"));
    Ok(url)
}

fn portal_client(timeout: Duration) -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent("Mossbridge/0.1")
        .timeout(timeout)
        .redirect(Policy::limited(3));
    if let Ok(proxy) =
        std::env::var("MOSSBRIDGE_PROXY").or_else(|_| std::env::var("MC_LAUNCHER_PROXY"))
    {
        builder = builder.proxy(reqwest::Proxy::all(&proxy)?);
    }
    builder.build().context("创建服务器 CLI HTTP 客户端失败")
}

fn send_authorized(client: &Client, url: Url, access_key: &str) -> Result<Response> {
    let mut request = client.get(url.clone());
    if !access_key.trim().is_empty() {
        request = request.bearer_auth(access_key.trim());
    }
    let response = request
        .send()
        .with_context(|| format!("连接服务器 CLI 失败：{url}"))?;
    if matches!(response.status().as_u16(), 401 | 403) {
        bail!("鉴权失败，请检查服务器 CLI 访问密钥");
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("服务器 CLI 没有提供整合包目录");
    }
    if !response.status().is_success() {
        bail!("服务器 CLI 返回 HTTP {}", response.status());
    }
    Ok(response)
}

fn file_matches(path: &Path, size: u64, sha256: &str) -> Result<bool> {
    if fs::metadata(path)?.len() != size {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()).eq_ignore_ascii_case(sha256))
}
