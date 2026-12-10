pub mod arguments;
pub mod auth;
pub mod curseforge;
pub mod curseforge_key;
pub mod game_options;
pub mod http;
pub mod java;
pub mod java_install;
pub mod launch;
pub mod loader;
pub mod packs;
pub mod paths;
mod process;
pub mod server_account;
pub mod server_status;
pub mod server_sync;
pub mod transaction;
pub mod version;

pub use curseforge_key::{
    CURSEFORGE_API_KEY_ENV, clear_curseforge_api_key, configured_curseforge_api_key,
    save_curseforge_api_key,
};
pub use game_options::{
    DEFAULT_GAME_LANGUAGE, DEFAULT_MASTER_VOLUME, DEFAULT_MOUSE_SENSITIVITY, GameOptions,
    SUPPORTED_GAME_LANGUAGES, configure_game_options, normalize_game_language,
};
pub use java::{JavaRuntime, detect_java, inspect_java};
pub use java_install::install_temurin_jre;
pub use launch::{LaunchConfig, PreparedLaunch, launch, offline_uuid, prepare_launch};
pub use loader::{
    LoaderInstallProgress, LoaderInstallResult, install_forge, install_loader, install_neoforge,
};
pub use packs::{
    FileSide, LoaderKind, LoaderRef, PackContent, PackDescriptor, PackExportOptions,
    PackExportReport, PackFile, PackFormat, PackInstallOptions, PackInstallProgress,
    PackInstallReport, PackOverride, PackPackage, export_instance_mrpack, inspect_pack,
    install_pack, install_pack_with_options,
};
pub use paths::GamePaths;
pub use server_account::{
    ServerAccountRecord, ServerAccountStore, clear_server_account_token,
    clear_server_cli_access_key, delete_account_skin, download_account_skin, enroll_account,
    fetch_account_config, fetch_current_account, load_server_account_token,
    load_server_cli_access_key, normalize_cli_url, parse_skin_model, rebind_account,
    rename_account, save_server_account_token, save_server_cli_access_key, upload_account_skin,
    validate_skin_bytes, verify_account_session,
};
pub use server_status::{ServerStatus, parse_server_address, ping_server};
pub use server_sync::{
    ServerSyncApplied, ServerSyncStatus, apply_server_sync, check_server_sync,
    check_server_sync_with_manifest,
};
pub use version::{InstalledVersion, install_version, prepare_local_version};

pub const LAUNCHER_NAME: &str = "mossbridge";
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub use auth::{
    AuthSession, AuthenticatedAccount, DeviceCodePrompt, MICROSOFT_CLIENT_ID_ENV, MinecraftProfile,
    authenticate_with_device_code, microsoft_client_id, refresh_saved_account, saved_profile,
    sign_out,
};
