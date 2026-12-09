mod commands;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{env, path::Path, path::PathBuf};
use tauri::Manager;

#[derive(Clone)]
pub struct AppState {
    data_root: PathBuf,
    busy: Arc<AtomicBool>,
}

impl AppState {
    fn new(data_root: PathBuf) -> Self {
        Self {
            data_root,
            busy: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .build(),
            )?;

            let data_root = data_root(app.handle())?;
            std::fs::create_dir_all(&data_root)?;
            log::info!("launcher started with data root {}", data_root.display());
            app.manage(AppState::new(data_root));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_launcher_status,
            commands::get_server_status,
            commands::check_server_sync,
            commands::apply_server_sync,
            commands::inspect_pack_file,
            commands::prepare_game,
            commands::launch_game
        ])
        .run(tauri::generate_context!())
        .expect("error while building tauri application");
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
