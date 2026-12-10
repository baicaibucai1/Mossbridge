use crate::instances::{CreateInstanceRequest, InstanceList, InstanceView};
use crate::{AppState, mark_idle, try_mark_busy};
use launcher_core::{
    GamePaths, InstalledVersion, LaunchConfig, LoaderKind, LoaderRef, MinecraftProfile,
    PackContent, PackDescriptor, PackExportOptions, PackExportReport, PackFormat,
    authenticate_with_device_code, detect_java, http, inspect_pack, install_loader,
    install_version, launch, microsoft_client_id, ping_server, refresh_saved_account,
    saved_profile, sign_out,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};

const GAME_VERSION: &str = "1.21.1";
const REQUIRED_JAVA_MAJOR: u32 = 21;
const COMPILED_MICROSOFT_CLIENT_ID: Option<&str> = option_env!("MOSSBRIDGE_MS_CLIENT_ID");

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherStatus {
    launcher_version: String,
    data_root: String,
    install_root: String,
    instance_id: String,
    instance_name: String,
    instance_server: String,
    instance_auto_join: bool,
    java_path: Option<String>,
    java_version: Option<String>,
    java_error: Option<String>,
    java_required_major: u32,
    java_install_supported: bool,
    game_version: String,
    curseforge_key_configured: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemoryStatus {
    total_mb: u64,
    available_mb: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedGame {
    installed: bool,
    version: String,
    data_root: String,
    install_root: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaInstallResult {
    path: String,
    version: String,
    major: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    username: String,
    memory_mb: u32,
    server: Option<String>,
    width: u32,
    height: u32,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    mouse_sensitivity: Option<f32>,
    #[serde(default)]
    master_volume: Option<f32>,
    #[serde(default)]
    client_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LaunchStarted {
    pid: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    configured: bool,
    profile: Option<MinecraftProfile>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseForgeKeyStatus {
    configured: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportInstanceRequest {
    destination: String,
    include_user_files: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInspection {
    path: String,
    file_name: String,
    format: PackFormat,
    name: String,
    version: String,
    game_version: Option<String>,
    loader: Option<LoaderRef>,
    pub(crate) server: Option<String>,
    pub(crate) server_name: Option<String>,
    auto_join: bool,
    file_count: usize,
    client_file_count: usize,
    hashed_file_count: usize,
    total_download_bytes: u64,
    override_count: usize,
    download_hosts: Vec<String>,
    package_count: usize,
    embedded_file_count: usize,
    embedded_bytes: u64,
    content: Vec<PackContent>,
    install_supported: bool,
    install_blocked_reason: Option<String>,
    confidence: f32,
    missing: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
struct StagePayload {
    stage: String,
    message: String,
    level: String,
}

#[derive(Clone, Debug, Serialize)]
struct ExitedPayload {
    code: Option<i32>,
    success: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JavaInstallPayload {
    phase: String,
    message: String,
    downloaded_bytes: Option<u64>,
    total_bytes: Option<u64>,
}

#[tauri::command]
pub async fn get_launcher_status(state: State<'_, AppState>) -> Result<LauncherStatus, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || build_launcher_status(&state))
        .await
        .map_err(|error| format!("运行环境检查任务失败: {error}"))?
}

#[tauri::command]
pub fn get_system_memory() -> Result<SystemMemoryStatus, String> {
    let memory = crate::system_memory::read_system_memory()
        .ok_or_else(|| "无法读取系统内存信息".to_string())?;
    Ok(SystemMemoryStatus {
        total_mb: memory.total_mb,
        available_mb: memory.available_mb,
    })
}

fn build_launcher_status(state: &AppState) -> Result<LauncherStatus, String> {
    let instance = state
        .active_instance()
        .map_err(|error| format!("读取当前实例失败: {error:#}"))?;
    let java = detect_java(&java_roots(state), REQUIRED_JAVA_MAJOR);
    let java_error = java.as_ref().err().map(|error| format!("{error:#}"));
    let java = java.ok();
    log::info!(
        "launcher status requested: java={}",
        java.as_ref()
            .map(|runtime| runtime.path.display().to_string())
            .unwrap_or_else(|| "missing".to_string())
    );
    let game_version = instance
        .minecraft_version
        .clone()
        .unwrap_or_else(|| GAME_VERSION.to_string());

    Ok(LauncherStatus {
        launcher_version: env!("CARGO_PKG_VERSION").to_string(),
        data_root: instance.game_root.to_string_lossy().into_owned(),
        install_root: state.install_root.to_string_lossy().into_owned(),
        instance_id: instance.id,
        instance_name: instance.name,
        instance_server: instance.server,
        instance_auto_join: instance.auto_join,
        java_path: java
            .as_ref()
            .map(|runtime| runtime.path.to_string_lossy().into_owned()),
        java_version: java.map(|runtime| runtime.version),
        java_error,
        java_required_major: REQUIRED_JAVA_MAJOR,
        java_install_supported: cfg!(all(windows, target_arch = "x86_64")),
        game_version,
        curseforge_key_configured: launcher_core::configured_curseforge_api_key()
            .ok()
            .flatten()
            .is_some(),
    })
}

#[tauri::command]
pub fn get_instances(state: State<'_, AppState>) -> Result<InstanceList, String> {
    state
        .list_instances()
        .map_err(|error| format!("读取实例列表失败: {error:#}"))
}

#[tauri::command]
pub fn switch_instance(id: String, state: State<'_, AppState>) -> Result<InstanceView, String> {
    if id.trim().is_empty() {
        return Err("实例 ID 为空".to_string());
    }

    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待游戏退出或当前操作结束".to_string());
    }
    let result = state.switch_instance(id.trim());
    mark_idle(&state);
    result.map_err(|error| format!("切换实例失败: {error:#}"))
}

#[tauri::command]
pub fn create_instance(
    request: CreateInstanceRequest,
    state: State<'_, AppState>,
) -> Result<InstanceView, String> {
    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待游戏退出或当前操作结束".to_string());
    }
    let result = state.create_instance(&request);
    mark_idle(&state);
    result.map_err(|error| format!("创建实例失败: {error:#}"))
}

#[tauri::command]
pub fn update_instance_server(
    server: String,
    state: State<'_, AppState>,
) -> Result<InstanceView, String> {
    state
        .update_instance_server(&server)
        .map_err(|error| format!("保存服务器地址失败: {error:#}"))
}

#[tauri::command]
pub async fn inspect_pack_file(path: String) -> Result<PackInspection, String> {
    let path = PathBuf::from(path);
    if path.as_os_str().is_empty() {
        return Err("整合包路径为空".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || inspect_pack_for_display(&path))
        .await
        .map_err(|error| format!("整合包识别任务失败: {error}"))?
        .map_err(|error| format!("整合包识别失败: {error:#}"))
}

#[tauri::command]
pub async fn export_instance_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ExportInstanceRequest,
) -> Result<PackExportReport, String> {
    let destination = request.destination.trim();
    if destination.is_empty() {
        return Err("导出路径为空".to_string());
    }
    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }
    let instance = match state.active_instance() {
        Ok(instance) => instance,
        Err(error) => {
            mark_idle(&state);
            return Err(format!("读取当前实例失败: {error:#}"));
        }
    };
    let game_version = instance
        .minecraft_version
        .clone()
        .unwrap_or_else(|| GAME_VERSION.to_string());
    let version = format!(
        "export-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default()
    );
    let options = PackExportOptions {
        server_name: Some(instance.name.clone()),
        name: instance.name,
        version,
        game_version,
        loader: instance.loader,
        server: Some(instance.server),
        auto_join: instance.auto_join,
        include_user_files: request.include_user_files,
    };
    let app_for_task = app.clone();
    let destination = PathBuf::from(destination);
    let game_root = instance.game_root;
    let joined = tauri::async_runtime::spawn_blocking(move || {
        emit_stage(&app_for_task, "preparing", "正在整理实例文件", "info");
        launcher_core::export_instance_mrpack(&game_root, &destination, &options, |progress| {
            emit_stage(
                &app_for_task,
                "preparing",
                format!(
                    "正在导出整合包 {}/{}：{}",
                    progress.current, progress.total, progress.path
                ),
                "info",
            );
        })
    })
    .await;
    mark_idle(&state);
    let result = joined.map_err(|error| format!("整合包导出任务失败: {error}"))?;
    result.map_err(|error| format!("整合包导出失败: {error:#}"))
}

#[tauri::command]
pub async fn install_java(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<JavaInstallResult, String> {
    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }

    let java_root = state.java_root.clone();
    let app_for_task = app.clone();
    let joined = tauri::async_runtime::spawn_blocking(move || {
        emit_java_install(
            &app_for_task,
            "metadata",
            "正在获取 Temurin Java 21 运行时信息",
            None,
            None,
        );
        let mut last_percent = u64::MAX;
        let runtime = launcher_core::install_temurin_jre(
            &java_root,
            REQUIRED_JAVA_MAJOR,
            |downloaded, total| {
                let percent = downloaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .unwrap_or(0);
                if percent != last_percent {
                    last_percent = percent;
                    emit_java_install(
                        &app_for_task,
                        "downloading",
                        &format!(
                            "正在下载 Java 21：{}%（{} / {} MiB）",
                            percent,
                            downloaded / (1024 * 1024),
                            total / (1024 * 1024)
                        ),
                        Some(downloaded),
                        Some(total),
                    );
                }
            },
        )?;
        emit_java_install(
            &app_for_task,
            "complete",
            &format!("Java {} 已安装并完成校验", runtime.version),
            None,
            None,
        );
        Ok::<_, anyhow::Error>(JavaInstallResult {
            path: runtime.path.to_string_lossy().into_owned(),
            version: runtime.version,
            major: runtime.major,
        })
    })
    .await;
    mark_idle(&state);
    let result = joined.map_err(|error| format!("Java 安装任务失败: {error}"))?;
    result.map_err(|error| format!("Java 安装失败: {error:#}"))
}

pub(crate) fn inspect_pack_for_display(path: &std::path::Path) -> anyhow::Result<PackInspection> {
    let display_path = path.to_string_lossy().into_owned();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("未命名整合包")
        .to_string();
    let descriptor = inspect_pack(path)?;

    log::info!(
        "inspected modpack {}: format={:?}, files={}, overrides={}",
        display_path,
        descriptor.format,
        descriptor.files.len(),
        descriptor.overrides.len()
    );

    let file_count = descriptor.files.len();
    let client_file_count = descriptor.client_file_count();
    let hashed_file_count = descriptor.hashed_file_count();
    let total_download_bytes = descriptor.total_download_bytes();
    let override_count = descriptor.overrides.len();
    let download_hosts = descriptor.download_hosts();
    let package_count = descriptor.packages.len();
    let embedded_file_count = descriptor.embedded_file_count;
    let embedded_bytes = descriptor.embedded_bytes;
    let install_blocked_reason = pack_install_blocker(&descriptor);
    let install_supported = install_blocked_reason.is_none();

    Ok(PackInspection {
        path: display_path,
        file_name,
        format: descriptor.format,
        name: descriptor.name,
        version: descriptor.version,
        game_version: descriptor.game_version,
        loader: descriptor.loader,
        server: descriptor.server,
        server_name: descriptor.server_name,
        auto_join: descriptor.auto_join,
        file_count,
        client_file_count,
        hashed_file_count,
        total_download_bytes,
        override_count,
        download_hosts,
        package_count,
        embedded_file_count,
        embedded_bytes,
        content: descriptor.content,
        install_supported,
        install_blocked_reason,
        confidence: descriptor.confidence,
        missing: descriptor.missing,
        warnings: descriptor.warnings,
    })
}

pub(crate) fn pack_install_blocker(descriptor: &PackDescriptor) -> Option<String> {
    if descriptor.game_version.is_none() {
        return Some("整合包未声明 Minecraft 版本，无法安全创建实例。".to_string());
    }
    match descriptor.format {
        PackFormat::Modrinth | PackFormat::CurseForge => None,
        PackFormat::MultiMc => {
            Some("MultiMC / Prism 实例导入尚未接入；当前仅支持识别。".to_string())
        }
        PackFormat::CompleteZip => {
            let contains_mods = descriptor
                .content
                .iter()
                .any(|content| content.path.eq_ignore_ascii_case("mods"));
            if descriptor.loader.is_none() && contains_mods {
                return Some(
                    "完整实例 ZIP 包含 mods，但无法确定加载器版本，已阻止安装。".to_string(),
                );
            }
            None
        }
    }
}

#[tauri::command]
pub async fn get_server_status(address: String) -> Result<launcher_core::ServerStatus, String> {
    if address.trim().is_empty() {
        return Err("服务器地址为空".to_string());
    }

    tauri::async_runtime::spawn_blocking(move || ping_server(&address))
        .await
        .map_err(|error| format!("服务器状态任务失败: {error}"))?
        .map_err(|error| format!("服务器状态查询失败: {error:#}"))
}

#[tauri::command]
pub async fn check_server_sync(
    address: String,
    state: State<'_, AppState>,
) -> Result<launcher_core::ServerSyncStatus, String> {
    if address.trim().is_empty() {
        return Err("服务器地址为空".to_string());
    }

    let state = state.inner().clone();
    let instance = state
        .active_instance()
        .map_err(|error| format!("读取当前实例失败: {error:#}"))?;
    let instance_id = instance.id;
    let game_root = instance.game_root;
    let status = tauri::async_runtime::spawn_blocking(move || {
        launcher_core::check_server_sync(&address, &game_root)
    })
    .await
    .map_err(|error| format!("同步检查任务失败: {error}"))?;
    let status = status.map_err(|error| format!("同步检查失败: {error:#}"))?;

    if status.supported
        && let Err(error) = state.update_instance_runtime_for(
            &instance_id,
            status.minecraft.as_deref(),
            status.loader.clone(),
        )
    {
        log::warn!("could not persist server runtime metadata: {error:#}");
    }
    if let Some(auto_join) = status.auto_join
        && let Err(error) = state.update_instance_auto_join(&instance_id, auto_join)
    {
        log::warn!("could not persist server auto-join setting: {error:#}");
    }
    Ok(status)
}

#[tauri::command]
pub async fn apply_server_sync(
    address: String,
    state: State<'_, AppState>,
) -> Result<launcher_core::ServerSyncApplied, String> {
    if address.trim().is_empty() {
        return Err("服务器地址为空".to_string());
    }

    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }
    let game_root = state
        .active_instance()
        .map_err(|error| format!("读取当前实例失败: {error:#}"))?
        .game_root;
    let result = tauri::async_runtime::spawn_blocking(move || {
        launcher_core::apply_server_sync(&address, &game_root, None)
    })
    .await;
    mark_idle(&state);

    match result {
        Ok(result) => result.map_err(|error| format!("客户端更新失败: {error:#}")),
        Err(error) => Err(format!("客户端更新任务失败: {error}")),
    }
}

#[tauri::command]
pub fn get_account_status() -> Result<AccountStatus, String> {
    let profile = saved_profile().map_err(|error| format!("读取微软账号失败: {error:#}"))?;
    Ok(AccountStatus {
        configured: resolve_microsoft_client_id(None).is_ok(),
        profile,
    })
}

#[tauri::command]
pub fn get_curseforge_key_status() -> Result<CurseForgeKeyStatus, String> {
    let configured = launcher_core::configured_curseforge_api_key()
        .map_err(|error| format!("读取 CurseForge API key 失败: {error:#}"))?
        .is_some();
    Ok(CurseForgeKeyStatus { configured })
}

#[tauri::command]
pub async fn set_curseforge_api_key(key: String) -> Result<CurseForgeKeyStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::save_curseforge_api_key(&key)
            .map_err(|error| format!("保存 CurseForge API key 失败: {error:#}"))
    })
    .await
    .map_err(|error| format!("CurseForge API key 保存任务失败: {error}"))??;
    Ok(CurseForgeKeyStatus { configured: true })
}

#[tauri::command]
pub async fn clear_curseforge_api_key() -> Result<CurseForgeKeyStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::clear_curseforge_api_key()
            .map_err(|error| format!("清除 CurseForge API key 失败: {error:#}"))
    })
    .await
    .map_err(|error| format!("CurseForge API key 清除任务失败: {error}"))??;
    Ok(CurseForgeKeyStatus { configured: false })
}

#[tauri::command]
pub async fn sign_in_microsoft(
    app: AppHandle,
    client_id: Option<String>,
) -> Result<MinecraftProfile, String> {
    let client_id = resolve_microsoft_client_id(client_id.as_deref())?;
    let app_for_task = app.clone();
    let joined =
        tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<MinecraftProfile> {
            let client = http::client()?;
            let account = authenticate_with_device_code(&client, &client_id, |prompt| {
                let _ = app_for_task.emit("launcher://auth-device-code", prompt.clone());
            })?;
            account.save()?;
            let profile = account.profile();
            let _ = app.emit("launcher://account-changed", profile.clone());
            Ok(profile)
        })
        .await
        .map_err(|error| format!("微软登录任务失败: {error}"))?;
    joined.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn refresh_microsoft_account() -> Result<MinecraftProfile, String> {
    let client_id = resolve_microsoft_client_id(None)?;
    let joined =
        tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<MinecraftProfile> {
            let client = http::client()?;
            let account = refresh_saved_account(&client, &client_id)?;
            Ok(account.profile())
        })
        .await
        .map_err(|error| format!("刷新微软账号任务失败: {error}"))?;
    joined.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub fn sign_out_microsoft() -> Result<(), String> {
    sign_out().map_err(|error| format!("退出微软账号失败: {error:#}"))
}

fn resolve_microsoft_client_id(explicit: Option<&str>) -> Result<String, String> {
    let runtime = std::env::var(launcher_core::MICROSOFT_CLIENT_ID_ENV).ok();
    let candidate = explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            runtime
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .or(COMPILED_MICROSOFT_CLIENT_ID);
    microsoft_client_id(candidate).map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn prepare_game(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PreparedGame, String> {
    let state = state.inner().clone();
    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }
    log::info!("preparing active instance runtime");

    let app_for_task = app.clone();
    let install_root = state.install_root.clone();
    let instance = match state.active_instance() {
        Ok(instance) => instance,
        Err(error) => {
            mark_idle(&state);
            return Err(format!("读取当前实例失败: {error:#}"));
        }
    };
    let instance_root = instance.game_root.clone();
    let java_path = detect_java(&java_roots(&state), REQUIRED_JAVA_MAJOR)
        .ok()
        .map(|runtime| runtime.path);
    let joined = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<PreparedGame> {
        emit_stage(&app_for_task, "checking", "正在检查实例运行环境", "info");
        let paths = GamePaths::new(install_root.clone());
        let client = http::client()?;
        let installed = prepare_instance_runtime(
            &client,
            &paths,
            &instance,
            java_path.as_deref(),
            |stage, message| {
                emit_stage(&app_for_task, stage, message, "info");
            },
        )?;
        emit_stage(
            &app_for_task,
            "preparing",
            "客户端依赖已准备完成",
            "success",
        );
        Ok(PreparedGame {
            installed: true,
            version: installed.id,
            data_root: instance_root.to_string_lossy().into_owned(),
            install_root: install_root.to_string_lossy().into_owned(),
        })
    })
    .await;
    mark_idle(&state);
    let result = joined.map_err(|error| format!("后台准备任务失败: {error}"))?;
    result.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub async fn launch_game(
    app: AppHandle,
    state: State<'_, AppState>,
    request: LaunchRequest,
) -> Result<LaunchStarted, String> {
    let request = normalize_launch_request(request)?;
    let state = state.inner().clone();
    let instance = state
        .active_instance()
        .map_err(|error| format!("读取当前实例失败: {error:#}"))?;
    let launch_account = crate::server_accounts::resolve_launch_account(&state, &instance.server)
        .map_err(|error| format!("读取当前实例服务器账户失败: {error:#}"))?;
    let java = detect_java(&java_roots(&state), REQUIRED_JAVA_MAJOR)
        .map_err(|error| format!("{error:#}"))?;
    log::info!("launch requested with {}", java.path.display());

    if !try_mark_busy(&state) {
        return Err("已有任务正在进行，请等待当前操作结束".to_string());
    }

    let app_for_task = app.clone();
    let state_for_task = state.clone();
    let install_root = state.install_root.clone();
    let instance_root = instance.game_root.clone();
    let auto_join = instance.auto_join;
    let java_path = java.path;
    let joined = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<u32> {
        emit_stage(
            &app_for_task,
            "checking",
            "正在检查客户端文件与 Java 运行时",
            "info",
        );
        let paths = GamePaths::new(install_root);
        let client = http::client()?;
        let mut auth = if launch_account.is_none() && saved_profile()?.is_some() {
            emit_stage(&app_for_task, "checking", "正在刷新微软账号令牌", "info");
            let client_id = resolve_microsoft_client_id(request.client_id.as_deref())
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let account = refresh_saved_account(&client, &client_id)?;
            Some(account.session().clone())
        } else {
            None
        };
        let mut launch_uuid = None;
        let environment = Vec::new();
        let username = if let Some(account) = &launch_account {
            emit_stage(
                &app_for_task,
                "checking",
                "正在验证 Mossbridge 服务器账户",
                "info",
            );
            let verification = launcher_core::verify_account_session(
                &account.cli_url,
                &account.device_token,
                Some(&account.account.player_name),
            )?;
            if !verification.allowed {
                anyhow::bail!(
                    "服务器账户验证失败：{}",
                    verification
                        .reason
                        .unwrap_or_else(|| "服务器拒绝了当前账户".to_string())
                );
            }
            auth = None;
            let device_proof = mossbridge_protocol::device_proof_from_token(&account.device_token)
                .map_err(|error| anyhow::anyhow!("生成服务器账户登录证明失败: {error:#}"))?;
            launch_uuid = Some(device_proof);
            account.account.player_name.clone()
        } else {
            auth.as_ref()
                .map(|session| session.username().to_string())
                .unwrap_or(request.username)
        };
        let game_options = launcher_core::GameOptions {
            language: request
                .language
                .as_deref()
                .unwrap_or(launcher_core::DEFAULT_GAME_LANGUAGE)
                .to_string(),
            mouse_sensitivity: request
                .mouse_sensitivity
                .unwrap_or(launcher_core::DEFAULT_MOUSE_SENSITIVITY),
            master_volume: request
                .master_volume
                .unwrap_or(launcher_core::DEFAULT_MASTER_VOLUME),
        };
        emit_stage(
            &app_for_task,
            "preparing",
            "正在同步 Minecraft 游戏偏好",
            "info",
        );
        launcher_core::configure_game_options(&instance_root, &game_options)?;
        let installed = prepare_instance_runtime(
            &client,
            &paths,
            &instance,
            Some(&java_path),
            |stage, message| {
                emit_stage(&app_for_task, stage, message, "info");
            },
        )?;
        emit_stage(&app_for_task, "preparing", "正在生成启动参数", "info");

        let config = LaunchConfig {
            java: java_path,
            username,
            uuid: launch_uuid,
            memory_mb: request.memory_mb,
            width: request.width,
            height: request.height,
            game_dir: instance_root,
            server: if auto_join { request.server } else { None },
            auth,
            environment,
        };
        let mut child = launch(&installed, &paths, &config)?;
        let pid = child.id();

        emit_stage(
            &app_for_task,
            "running",
            format!("Minecraft 已启动，进程 PID {pid}"),
            "success",
        );

        std::thread::spawn(move || {
            let result = child.wait();
            mark_idle(&state_for_task);

            let payload = match result {
                Ok(status) => ExitedPayload {
                    code: status.code(),
                    success: status.success(),
                },
                Err(error) => {
                    emit_stage(
                        &app_for_task,
                        "error",
                        format!("无法等待 Minecraft 进程: {error}"),
                        "error",
                    );
                    ExitedPayload {
                        code: None,
                        success: false,
                    }
                }
            };

            let _ = app_for_task.emit("launcher://exited", payload);
        });

        Ok(pid)
    })
    .await;

    let result = match joined {
        Ok(result) => result,
        Err(error) => {
            mark_idle(&state);
            return Err(format!("后台启动任务失败: {error}"));
        }
    };

    match result {
        Ok(pid) => Ok(LaunchStarted { pid }),
        Err(error) => {
            mark_idle(&state);
            Err(format!("{error:#}"))
        }
    }
}

pub(crate) fn emit_stage(app: &AppHandle, stage: &str, message: impl Into<String>, level: &str) {
    let _ = app.emit(
        "launcher://stage",
        StagePayload {
            stage: stage.to_string(),
            message: message.into(),
            level: level.to_string(),
        },
    );
}

fn emit_java_install(
    app: &AppHandle,
    phase: &str,
    message: &str,
    downloaded_bytes: Option<u64>,
    total_bytes: Option<u64>,
) {
    let _ = app.emit(
        "launcher://java-install",
        JavaInstallPayload {
            phase: phase.to_string(),
            message: message.to_string(),
            downloaded_bytes,
            total_bytes,
        },
    );
}

fn java_roots(state: &AppState) -> Vec<PathBuf> {
    let mut roots = vec![state.java_root.join("runtime")];

    if cfg!(debug_assertions) {
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        roots.push(workspace.join(".tools"));
    }

    roots
}

fn prepare_instance_runtime<F>(
    client: &reqwest::blocking::Client,
    paths: &GamePaths,
    instance: &crate::instances::ActiveInstance,
    java: Option<&std::path::Path>,
    mut emit: F,
) -> anyhow::Result<InstalledVersion>
where
    F: FnMut(&str, String),
{
    let minecraft_version = instance
        .minecraft_version
        .as_deref()
        .unwrap_or(GAME_VERSION);
    let loader = instance.loader.as_ref();

    match loader.map(|loader| loader.kind) {
        None | Some(LoaderKind::Vanilla) => {
            emit(
                "downloading",
                format!("正在校验 Minecraft {minecraft_version} 版本、资源与运行库"),
            );
            install_version(client, paths, minecraft_version)
        }
        Some(kind) => {
            let loader = loader.expect("loader kind came from loader reference");
            emit(
                "checking",
                format!(
                    "正在准备 Minecraft {minecraft_version} + {} {}",
                    loader_label(kind),
                    loader.version
                ),
            );
            let result =
                install_loader(client, paths, minecraft_version, loader, java, |progress| {
                    emit(progress.stage, progress.message)
                })?;
            Ok(result.version)
        }
    }
}

fn loader_label(kind: LoaderKind) -> &'static str {
    match kind {
        LoaderKind::Vanilla => "Vanilla",
        LoaderKind::Fabric => "Fabric",
        LoaderKind::Quilt => "Quilt",
        LoaderKind::Forge => "Forge",
        LoaderKind::NeoForge => "NeoForge",
    }
}

fn normalize_launch_request(mut request: LaunchRequest) -> Result<LaunchRequest, String> {
    request.username = request.username.trim().to_string();
    if request.username.is_empty() || request.username.chars().count() > 16 {
        return Err("游戏用户名长度必须为 1 到 16 个字符".to_string());
    }
    if request
        .username
        .chars()
        .any(|character| character.is_control())
    {
        return Err("游戏用户名包含不可用字符".to_string());
    }

    request.memory_mb = request.memory_mb.clamp(512, 16_384);
    request.width = request.width.clamp(854, 7_680);
    request.height = request.height.clamp(480, 4_320);
    request.server = request
        .server
        .map(|server| server.trim().to_string())
        .filter(|server| !server.is_empty());
    let game_options = launcher_core::GameOptions {
        language: request
            .language
            .as_deref()
            .unwrap_or(launcher_core::DEFAULT_GAME_LANGUAGE)
            .to_string(),
        mouse_sensitivity: request
            .mouse_sensitivity
            .unwrap_or(launcher_core::DEFAULT_MOUSE_SENSITIVITY),
        master_volume: request
            .master_volume
            .unwrap_or(launcher_core::DEFAULT_MASTER_VOLUME),
    }
    .normalized()
    .map_err(|error| format!("{error:#}"))?;
    request.language = Some(game_options.language);
    request.mouse_sensitivity = Some(game_options.mouse_sensitivity);
    request.master_volume = Some(game_options.master_volume);
    request.client_id = request
        .client_id
        .map(|client_id| client_id.trim().to_string())
        .filter(|client_id| !client_id.is_empty());

    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::{LaunchRequest, normalize_launch_request};

    fn request(username: &str) -> LaunchRequest {
        LaunchRequest {
            username: username.to_string(),
            memory_mb: 2048,
            server: Some("  ".to_string()),
            width: 1280,
            height: 720,
            language: None,
            mouse_sensitivity: None,
            master_volume: None,
            client_id: None,
        }
    }

    #[test]
    fn rejects_empty_and_overlong_usernames() {
        assert!(normalize_launch_request(request("")).is_err());
        assert!(normalize_launch_request(request("12345678901234567")).is_err());
    }

    #[test]
    fn clamps_runtime_values_and_clears_blank_server() {
        let mut value = request("Player");
        value.memory_mb = 32;
        value.width = 100;
        value.height = 100;
        value.language = Some("EN_US".to_string());
        value.mouse_sensitivity = Some(2.0);
        value.master_volume = Some(-0.5);
        value.client_id = Some("  azure-app-id  ".to_string());

        let normalized = normalize_launch_request(value).unwrap();
        assert_eq!(normalized.memory_mb, 512);
        assert_eq!(normalized.width, 854);
        assert_eq!(normalized.height, 480);
        assert!(normalized.server.is_none());
        assert_eq!(normalized.language.as_deref(), Some("en_us"));
        assert_eq!(normalized.mouse_sensitivity, Some(1.0));
        assert_eq!(normalized.master_volume, Some(0.0));
        assert_eq!(normalized.client_id.as_deref(), Some("azure-app-id"));
    }

    #[test]
    fn applies_uniform_game_preference_defaults() {
        let normalized = normalize_launch_request(request("Player")).unwrap();

        assert_eq!(normalized.language.as_deref(), Some("zh_cn"));
        assert_eq!(normalized.mouse_sensitivity, Some(0.5));
        assert_eq!(normalized.master_volume, Some(1.0));
    }
}
