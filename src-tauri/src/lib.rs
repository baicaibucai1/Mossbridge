mod commands;
mod instances;
mod pack_portal;
mod server_accounts;
mod system_memory;

use anyhow::Context;
use std::sync::{
    Arc, RwLock,
    atomic::{AtomicBool, Ordering},
};
use std::{env, path::Path, path::PathBuf};
use tauri::{
    Manager,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

#[derive(Clone)]
pub struct AppState {
    pub(crate) install_root: PathBuf,
    pub(crate) java_root: PathBuf,
    instances: Arc<RwLock<instances::InstanceManager>>,
    pub(crate) server_accounts: Arc<RwLock<launcher_core::ServerAccountStore>>,
    busy: Arc<AtomicBool>,
}

impl AppState {
    fn new(
        install_root: PathBuf,
        java_root: PathBuf,
        manager: instances::InstanceManager,
        server_accounts: launcher_core::ServerAccountStore,
    ) -> Self {
        Self {
            install_root,
            java_root,
            instances: Arc::new(RwLock::new(manager)),
            server_accounts: Arc::new(RwLock::new(server_accounts)),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn active_instance(&self) -> anyhow::Result<instances::ActiveInstance> {
        self.instances
            .read()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .active()
    }

    pub(crate) fn list_instances(&self) -> anyhow::Result<instances::InstanceList> {
        Ok(self
            .instances
            .read()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .list())
    }

    pub(crate) fn switch_instance(&self, id: &str) -> anyhow::Result<instances::InstanceView> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .switch(id)
    }

    pub(crate) fn create_instance(
        &self,
        request: &instances::CreateInstanceRequest,
    ) -> anyhow::Result<instances::InstanceView> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .create(request)
    }

    pub(crate) fn update_instance_runtime_for(
        &self,
        id: &str,
        minecraft_version: Option<&str>,
        loader: Option<launcher_core::LoaderRef>,
    ) -> anyhow::Result<instances::InstanceView> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .update_runtime_for(id, minecraft_version, loader)
    }

    pub(crate) fn update_instance_server(
        &self,
        server: &str,
    ) -> anyhow::Result<instances::InstanceView> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .update_server(server)
    }

    pub(crate) fn update_instance_auto_join(
        &self,
        id: &str,
        auto_join: bool,
    ) -> anyhow::Result<()> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .update_auto_join_for(id, auto_join)
    }

    pub(crate) fn remove_instance(&self, id: &str, fallback_active: &str) -> anyhow::Result<()> {
        self.instances
            .write()
            .map_err(|_| anyhow::anyhow!("instance state lock is poisoned"))?
            .remove(id, fallback_active)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .build(),
            )?;

            let install_root = data_root(app.handle())?;
            std::fs::create_dir_all(&install_root)?;
            let java_root = install_root
                .parent()
                .context("install root has no parent directory")?
                .join("java");
            std::fs::create_dir_all(&java_root)?;
            let manager = instances::InstanceManager::load(
                install_root.clone(),
                instances::DEFAULT_SERVER_ADDRESS,
            )?;
            let account_store_path = install_root
                .parent()
                .context("install root has no parent directory")?
                .join("server-accounts.json");
            let server_accounts =
                launcher_core::ServerAccountStore::load(account_store_path.clone())?;
            let active = manager.active()?;
            log::info!(
                "launcher started: install root {}, active instance {} ({})",
                install_root.display(),
                active.name,
                active.game_root.display()
            );
            log::info!("managed Java root: {}", java_root.display());
            log::info!("server account store: {}", account_store_path.display());
            app.manage(AppState::new(
                install_root,
                java_root,
                manager,
                server_accounts,
            ));
            if let Err(error) = setup_tray(app.handle()) {
                log::warn!("could not initialize system tray: {error}");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    log::warn!("could not hide launcher window: {error}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_launcher_status,
            commands::get_system_memory,
            commands::get_instances,
            commands::switch_instance,
            commands::create_instance,
            commands::update_instance_server,
            commands::get_server_status,
            commands::check_server_sync,
            commands::apply_server_sync,
            commands::get_account_status,
            commands::get_curseforge_key_status,
            commands::set_curseforge_api_key,
            commands::clear_curseforge_api_key,
            commands::sign_in_microsoft,
            commands::refresh_microsoft_account,
            commands::sign_out_microsoft,
            commands::inspect_pack_file,
            commands::export_instance_pack,
            pack_portal::list_server_packs,
            pack_portal::download_server_pack,
            pack_portal::install_pack_instance,
            server_accounts::list_server_accounts,
            server_accounts::connect_server_account,
            server_accounts::enroll_server_account,
            server_accounts::rebind_server_account,
            server_accounts::refresh_server_account,
            server_accounts::rename_server_account,
            server_accounts::upload_server_account_skin,
            server_accounts::delete_server_account_skin,
            server_accounts::delete_server_account,
            server_accounts::set_active_server_account,
            server_accounts::get_server_account_skin,
            commands::install_java,
            commands::prepare_game,
            commands::launch_game
        ])
        .run(tauri::generate_context!())
        .expect("error while building tauri application");
}

fn setup_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "打开 Mossbridge", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 Mossbridge", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Mossbridge")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "quit" => {
                if app.state::<AppState>().busy.load(Ordering::Acquire) {
                    log::warn!("quit requested while a launcher task is still running");
                    show_main_window(app);
                } else {
                    app.exit(0);
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn data_root(app: &tauri::AppHandle) -> anyhow::Result<PathBuf> {
    let configured = env::var_os("MOSSBRIDGE_HOME")
        .or_else(|| env::var_os("MC_LAUNCHER_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let app_data = app.path().data_dir().unwrap_or_else(|_| PathBuf::from("."));
            resolve_default_data_root(&app_data)
        });
    std::path::absolute(configured).map_err(Into::into)
}

fn resolve_default_data_root(app_data: &Path) -> PathBuf {
    let target = app_data.join("Mossbridge").join("minecraft");
    let legacy = app_data.join("MCLauncher").join("minecraft");

    if target.exists() || !legacy.exists() {
        return target;
    }

    if let Some(parent) = target.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        log::warn!(
            "could not create migration destination {}: {error}; continuing with legacy data root {}",
            parent.display(),
            legacy.display()
        );
        return legacy;
    }

    match std::fs::rename(&legacy, &target) {
        Ok(()) => {
            log::info!(
                "migrated launcher data from {} to {}",
                legacy.display(),
                target.display()
            );
            target
        }
        Err(error) => {
            log::warn!(
                "could not migrate launcher data from {} to {}: {error}; continuing with legacy data root",
                legacy.display(),
                target.display()
            );
            legacy
        }
    }
}

pub(crate) fn mark_idle(state: &AppState) {
    state.busy.store(false, Ordering::SeqCst);
}

pub(crate) fn try_mark_busy(state: &AppState) -> bool {
    state
        .busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::resolve_default_data_root;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_app_data(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "mossbridge-{label}-{}-{unique}",
            std::process::id()
        ))
    }

    #[test]
    fn migrates_legacy_data_root_when_target_is_absent() {
        let app_data = temporary_app_data("migration");
        let legacy = app_data.join("MCLauncher").join("minecraft");
        fs::create_dir_all(&legacy).expect("create legacy directory");
        fs::write(legacy.join("marker.txt"), b"legacy").expect("write marker");

        let resolved = resolve_default_data_root(&app_data);

        assert_eq!(resolved, app_data.join("Mossbridge").join("minecraft"));
        assert_eq!(
            fs::read(resolved.join("marker.txt")).expect("read migrated marker"),
            b"legacy"
        );
        assert!(!legacy.exists());
        fs::remove_dir_all(&app_data).expect("remove test directory");
    }

    #[test]
    fn keeps_an_existing_new_data_root_and_leaves_legacy_data_alone() {
        let app_data = temporary_app_data("existing");
        let target = app_data.join("Mossbridge").join("minecraft");
        let legacy = app_data.join("MCLauncher").join("minecraft");
        fs::create_dir_all(&target).expect("create target directory");
        fs::create_dir_all(&legacy).expect("create legacy directory");

        let resolved = resolve_default_data_root(&app_data);

        assert_eq!(resolved, target);
        assert!(legacy.exists());
        fs::remove_dir_all(&app_data).expect("remove test directory");
    }
}
