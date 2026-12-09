pub mod arguments;
pub mod auth;
pub mod http;
pub mod java;
pub mod java_install;
pub mod launch;
pub mod loader;
pub mod packs;
pub mod paths;
pub mod server_status;
pub mod server_sync;
pub mod version;

pub use java::{JavaRuntime, detect_java, inspect_java};
pub use java_install::install_temurin_jre;
pub use launch::{LaunchConfig, PreparedLaunch, launch, offline_uuid, prepare_launch};
pub use loader::{LoaderInstallProgress, LoaderInstallResult, install_neoforge};
pub use packs::{
    FileSide, LoaderKind, LoaderRef, PackContent, PackDescriptor, PackFile, PackFormat,
    PackInstallProgress, PackInstallReport, PackOverride, PackPackage, inspect_pack, install_pack,
};
pub use paths::GamePaths;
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
