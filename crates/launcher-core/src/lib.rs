pub mod arguments;
pub mod http;
pub mod java;
pub mod launch;
pub mod packs;
pub mod paths;
pub mod server_status;
pub mod version;

pub use java::{JavaRuntime, detect_java, inspect_java};
pub use launch::{LaunchConfig, launch, offline_uuid};
pub use packs::{
    FileSide, LoaderKind, LoaderRef, PackDescriptor, PackFile, PackFormat, PackOverride,
    inspect_pack,
};
pub use paths::GamePaths;
pub use server_status::{ServerStatus, parse_server_address, ping_server};
pub use version::{InstalledVersion, install_version};

pub const LAUNCHER_NAME: &str = "mossbridge";
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");
