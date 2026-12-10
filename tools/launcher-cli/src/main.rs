use anyhow::{Context, Result, bail};
use launcher_core::{
    GamePaths, LaunchConfig, LoaderKind, LoaderRef, PackExportOptions, PackInstallOptions,
    apply_server_sync, authenticate_with_device_code, check_server_sync_with_manifest,
    configured_curseforge_api_key, detect_java, export_instance_mrpack, http, inspect_java,
    inspect_pack, install_loader, install_pack_with_options, install_temurin_jre, install_version,
    launch, microsoft_client_id, ping_server, prepare_launch, prepare_local_version,
    refresh_saved_account, saved_profile, sign_out,
};
use std::collections::HashMap;
use std::env;
use std::path::PathBuf;
use std::process::Command;

const DEFAULT_VERSION: &str = "1.21.1";
const DEFAULT_ROOT: &str = ".minecraft-test";
const MINIMUM_JAVA_MAJOR: u32 = 21;

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1).collect::<Vec<_>>();
    let command = if args.is_empty() {
        "run".to_string()
    } else {
        args.remove(0)
    };

    match command.as_str() {
        "auth" => auth_command(&args),
        "doctor" => doctor(&args),
        "install" => install(&args),
        "java" => java_command(&args),
        "loader" => loader_command(&args),
        "launch" => launch_command(&args),
        "pack" => pack_command(&args),
        "server" => server_command(&args),
        "run" => run_command(&args),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => bail!("unknown command: {other} (use --help)"),
    }
}

fn auth_command(args: &[String]) -> Result<()> {
    let Some(subcommand) = args.first() else {
        bail!("missing auth subcommand (use `auth login`)");
    };
    match subcommand.as_str() {
        "login" => auth_login(&args[1..]),
        "status" => auth_status(),
        "refresh" => auth_refresh(&args[1..]),
        "logout" => auth_logout(),
        other => bail!("unknown auth subcommand: {other}"),
    }
}

fn auth_login(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let client_id = microsoft_client_id(flags.get("client-id").map(String::as_str))?;
    let client = http::client()?;
    let account = authenticate_with_device_code(&client, &client_id, |prompt| {
        eprintln!("{}", prompt.message);
        if let Some(uri) = &prompt.verification_uri_complete {
            eprintln!("可直接打开：{uri}");
        } else {
            eprintln!("请打开：{}", prompt.verification_uri);
            eprintln!("并输入代码：{}", prompt.user_code);
        }
        eprintln!("设备码将在 {} 秒后过期", prompt.expires_in);
    })?;
    account.save()?;
    let profile = account.profile();
    println!("Signed in as {} ({})", profile.name, profile.id);
    Ok(())
}

fn auth_status() -> Result<()> {
    match saved_profile()? {
        Some(profile) => println!("Signed in as {} ({})", profile.name, profile.id),
        None => println!("No saved account"),
    }
    Ok(())
}

fn auth_refresh(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let client_id = microsoft_client_id(flags.get("client-id").map(String::as_str))?;
    let client = http::client()?;
    let account = refresh_saved_account(&client, &client_id)?;
    let profile = account.profile();
    println!("Refreshed {} ({})", profile.name, profile.id);
    Ok(())
}

fn auth_logout() -> Result<()> {
    sign_out()?;
    println!("Signed out");
    Ok(())
}

fn loader_command(args: &[String]) -> Result<()> {
    let Some(subcommand) = args.first() else {
        bail!("missing loader subcommand (use `loader install`)");
    };
    match subcommand.as_str() {
        "install" => loader_install(&args[1..]),
        other => bail!("unknown loader subcommand: {other}"),
    }
}

fn loader_install(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let kind = flag(&flags, "loader", "neoforge");
    let kind = parse_loader_kind(&kind)?;
    let minecraft = flag(&flags, "minecraft", DEFAULT_VERSION);
    let loader_version = flags
        .get("loader-version")
        .context("missing --loader-version for loader install")?;
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let paths = GamePaths::new(root.clone());
    let client = http::client()?;
    let java = if matches!(kind, LoaderKind::Forge | LoaderKind::NeoForge) {
        Some(find_java(flags.get("java").map(String::as_str), &root)?)
    } else {
        None
    };
    let loader = LoaderRef {
        kind,
        version: loader_version.clone(),
    };
    let result = install_loader(
        &client,
        &paths,
        &minecraft,
        &loader,
        java.as_deref(),
        |progress| eprintln!("{}", progress.message),
    )?;
    println!(
        "Installed {} (minecraft {}, {} classpath entries, reused={})",
        result.loader_id,
        minecraft,
        result.version.classpath.len(),
        result.reused
    );
    if let Some(hash) = result.installer_sha256 {
        println!("installer sha256: {hash}");
    }
    Ok(())
}

fn java_command(args: &[String]) -> Result<()> {
    let Some(subcommand) = args.first() else {
        bail!("missing java subcommand (use `java install`)");
    };
    match subcommand.as_str() {
        "install" => java_install(&args[1..]),
        other => bail!("unknown java subcommand: {other}"),
    }
}

fn java_install(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let mut last_percent = u64::MAX;
    let runtime = install_temurin_jre(&root, MINIMUM_JAVA_MAJOR, |downloaded, total| {
        let percent = downloaded
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or(0);
        if percent != last_percent {
            last_percent = percent;
            eprintln!(
                "downloading Java 21: {percent}% ({} / {} MiB)",
                downloaded / (1024 * 1024),
                total / (1024 * 1024)
            );
        }
    })?;
    println!(
        "Installed Java {} at {}",
        runtime.version,
        runtime.path.display()
    );
    Ok(())
}

fn pack_command(args: &[String]) -> Result<()> {
    let Some(subcommand) = args.first() else {
        bail!("missing pack subcommand (use `pack inspect <file.mrpack>`)");
    };

    match subcommand.as_str() {
        "inspect" => pack_inspect(&args[1..]),
        "install" => pack_install(&args[1..]),
        "export" => pack_export(&args[1..]),
        other => bail!("unknown pack subcommand: {other}"),
    }
}

fn pack_inspect(args: &[String]) -> Result<()> {
    let path = match args {
        [path] if !path.starts_with("--") => PathBuf::from(path),
        _ => {
            let flags = parse_flags(args)?;
            let path = flags
                .get("path")
                .context("missing --path value for pack inspect")?;
            PathBuf::from(path)
        }
    };

    let descriptor = inspect_pack(&path)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&descriptor).context("serialize pack descriptor")?
    );
    Ok(())
}

fn pack_install(args: &[String]) -> Result<()> {
    let (path, flags) = match args {
        [path, remaining @ ..] if !path.starts_with("--") => {
            (PathBuf::from(path), parse_flags(remaining)?)
        }
        _ => {
            let flags = parse_flags(args)?;
            let path = flags
                .get("path")
                .context("missing pack path (use `pack install <file> --root <dir>`)")?;
            (PathBuf::from(path), flags)
        }
    };
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let api_key = match flags.get("curseforge-api-key") {
        Some(value) => Some(value.clone()),
        None => configured_curseforge_api_key()?,
    };
    let options = PackInstallOptions {
        curseforge_api_key: api_key,
    };
    let report = install_pack_with_options(&path, &root, &options, |progress| {
        eprintln!(
            "installing {}/{}: {}",
            progress.current, progress.total, progress.path
        );
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).context("serialize pack install report")?
    );
    Ok(())
}

fn pack_export(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let output = PathBuf::from(
        flags
            .get("output")
            .context("missing --output for pack export")?,
    );
    let name = flag(&flags, "name", "Mossbridge 实例");
    let version = flag(&flags, "version", "1.0.0");
    let game_version = flag(&flags, "minecraft", DEFAULT_VERSION);
    let loader_kind = parse_loader_kind(&flag(&flags, "loader", "vanilla"))?;
    let loader = if loader_kind == LoaderKind::Vanilla {
        None
    } else {
        Some(LoaderRef {
            kind: loader_kind,
            version: flags
                .get("loader-version")
                .context("missing --loader-version for pack export")?
                .clone(),
        })
    };
    let options = PackExportOptions {
        name,
        version,
        game_version,
        loader,
        server: flags.get("server").cloned(),
        server_name: flags.get("server-name").cloned(),
        auto_join: !flags.contains_key("no-auto-join"),
        include_user_files: flags.contains_key("include-user-files"),
    };
    let report = export_instance_mrpack(&root, &output, &options, |progress| {
        eprintln!(
            "exporting {}/{}: {}",
            progress.current, progress.total, progress.path
        );
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).context("serialize pack export report")?
    );
    Ok(())
}

fn parse_loader_kind(value: &str) -> Result<LoaderKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "vanilla" => Ok(LoaderKind::Vanilla),
        "fabric" => Ok(LoaderKind::Fabric),
        "quilt" => Ok(LoaderKind::Quilt),
        "forge" => Ok(LoaderKind::Forge),
        "neoforge" | "neo-forge" => Ok(LoaderKind::NeoForge),
        other => bail!("unsupported loader: {other}"),
    }
}

fn server_command(args: &[String]) -> Result<()> {
    let Some(subcommand) = args.first() else {
        bail!("missing server subcommand (use `server status <host:port>`)");
    };

    match subcommand.as_str() {
        "status" => server_status(&args[1..]),
        "sync" => server_sync_command(&args[1..]),
        "update" => server_update_command(&args[1..]),
        other => bail!("unknown server subcommand: {other}"),
    }
}

fn server_status(args: &[String]) -> Result<()> {
    let address = match args {
        [address] if !address.starts_with("--") => address.clone(),
        _ => {
            let flags = parse_flags(args)?;
            flags
                .get("address")
                .context("missing --address value for server status")?
                .clone()
        }
    };
    let status = ping_server(&address)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&status).context("serialize server status")?
    );
    Ok(())
}

fn server_sync_command(args: &[String]) -> Result<()> {
    let (address, remaining) = match args {
        [address, remaining @ ..] if !address.starts_with("--") => (address.clone(), remaining),
        _ => {
            let flags = parse_flags(args)?;
            let address = flags
                .get("address")
                .context("missing --address value for server sync")?
                .clone();
            print_server_sync(&address, &flags)?;
            return Ok(());
        }
    };

    let flags = parse_flags(remaining)?;
    print_server_sync(&address, &flags)
}

fn print_server_sync(address: &str, flags: &HashMap<String, String>) -> Result<()> {
    let root = PathBuf::from(flag(flags, "root", DEFAULT_ROOT));
    let status =
        check_server_sync_with_manifest(address, &root, flags.get("manifest").map(String::as_str))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&status).context("serialize server sync status")?
    );
    Ok(())
}

fn server_update_command(args: &[String]) -> Result<()> {
    let (address, remaining) = match args {
        [address, remaining @ ..] if !address.starts_with("--") => (address.clone(), remaining),
        _ => {
            let flags = parse_flags(args)?;
            let address = flags
                .get("address")
                .context("missing --address value for server update")?
                .clone();
            return print_server_update(&address, &flags);
        }
    };

    let flags = parse_flags(remaining)?;
    print_server_update(&address, &flags)
}

fn print_server_update(address: &str, flags: &HashMap<String, String>) -> Result<()> {
    let root = PathBuf::from(flag(flags, "root", DEFAULT_ROOT));
    let applied = apply_server_sync(address, &root, flags.get("manifest").map(String::as_str))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&applied).context("serialize server update result")?
    );
    Ok(())
}

fn install(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let version = flag(&flags, "version", DEFAULT_VERSION);
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let paths = GamePaths::new(root.clone());
    let client = http::client()?;
    let installed = install_version(&client, &paths, &version)?;
    println!(
        "Installed {} at {} ({} classpath entries)",
        installed.id,
        paths.display_root().display(),
        installed.classpath.len()
    );
    Ok(())
}

fn launch_command(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let version = flag(&flags, "version", DEFAULT_VERSION);
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let paths = GamePaths::new(root.clone());
    let mut username = flag(&flags, "username", "Player");
    let java = find_java(flags.get("java").map(String::as_str), &root)?;
    let memory_mb = flag(&flags, "memory", "2048")
        .parse::<u32>()
        .context("--memory must be a number")?;
    let width = flag(&flags, "width", "854")
        .parse::<u32>()
        .context("--width must be a number")?;
    let height = flag(&flags, "height", "480")
        .parse::<u32>()
        .context("--height must be a number")?;
    let game_dir = flags
        .get("game-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.display_root().to_path_buf());
    let server = flags.get("server").cloned();

    let client = http::client()?;
    let online = flags.contains_key("online");
    let auth = if online {
        let client_id = microsoft_client_id(flags.get("client-id").map(String::as_str))?;
        let account = refresh_saved_account(&client, &client_id)?;
        username = account.session().username().to_string();
        Some(account.session().clone())
    } else {
        None
    };
    let installed = if paths.version_json(&version).is_file() {
        prepare_local_version(&client, &paths, &version)?
    } else {
        install_version(&client, &paths, &version)?
    };

    let config = LaunchConfig {
        java,
        username,
        uuid: flags.get("uuid").cloned(),
        memory_mb,
        width,
        height,
        game_dir,
        server,
        auth,
        environment: Vec::new(),
    };

    if flags.contains_key("dry-run") {
        let plan = prepare_launch(&installed, &paths, &config)?;
        println!("java={}", plan.java.display());
        for argument in &plan.jvm_args {
            println!("jvm={argument}");
        }
        println!("main={}", plan.main_class);
        for argument in &plan.game_args {
            println!("game={argument}");
        }
        return Ok(());
    }

    let mut child = launch(&installed, &paths, &config)?;
    let status = child.wait().context("wait for Minecraft process")?;
    println!("Minecraft exited with {status}");
    Ok(())
}

fn run_command(args: &[String]) -> Result<()> {
    launch_command(args)
}

fn doctor(args: &[String]) -> Result<()> {
    let flags = parse_flags(args)?;
    let root = PathBuf::from(flag(&flags, "root", DEFAULT_ROOT));
    let java = find_java(flags.get("java").map(String::as_str), &root)?;

    println!("java: {}", java.display());
    let output = Command::new(&java)
        .arg("-version")
        .output()
        .with_context(|| format!("run {}", java.display()))?;
    print!("{}", String::from_utf8_lossy(&output.stderr));
    println!("root: {}", root.display());
    println!("default version: {DEFAULT_VERSION}");
    match http::configured_proxy_display() {
        Some(proxy) => println!("proxy: {proxy}"),
        None => println!("proxy: none"),
    }
    Ok(())
}

fn find_java(explicit: Option<&str>, root: &std::path::Path) -> Result<PathBuf> {
    if let Some(path) = explicit {
        let path = PathBuf::from(path);
        if !path.is_file() {
            bail!("--java path does not exist: {}", path.display());
        }
        let runtime =
            inspect_java(&path).with_context(|| format!("inspect Java at {}", path.display()))?;
        if runtime.major < MINIMUM_JAVA_MAJOR {
            bail!(
                "Java {} is too old; Minecraft 1.21.1 requires Java {MINIMUM_JAVA_MAJOR}+",
                runtime.major
            );
        }
        return Ok(runtime.path);
    }

    detect_java(
        &[
            root.join("runtime"),
            root.join("java"),
            root.join(".runtime"),
            PathBuf::from(".tools"),
        ],
        MINIMUM_JAVA_MAJOR,
    )
    .map(|runtime| runtime.path)
    .map_err(|error| error.context("Java not found; pass --java <path-to-java.exe>"))
}

fn parse_flags(args: &[String]) -> Result<HashMap<String, String>> {
    let mut flags = HashMap::new();
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        let Some(key) = argument.strip_prefix("--") else {
            bail!("unexpected argument: {argument}");
        };
        index += 1;
        let Some(value) = args.get(index).filter(|value| !value.starts_with("--")) else {
            flags.insert(key.to_string(), "true".to_string());
            continue;
        };
        flags.insert(key.to_string(), value.clone());
        index += 1;
    }
    Ok(flags)
}

fn flag(flags: &HashMap<String, String>, key: &str, default: &str) -> String {
    flags
        .get(key)
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn print_help() {
    println!(
        r#"mossbridge-cli

Commands:
  auth login [--client-id <azure-app-id>]
  auth status
  auth refresh [--client-id <azure-app-id>]
  auth logout
  doctor   [--java <path>] [--root <dir>]
  install  [--version 1.21.1] [--root <dir>]
  loader install --loader <vanilla|fabric|quilt|forge|neoforge> --loader-version <version>
           [--minecraft 1.21.1] [--root <dir>] [--java <path>]
  java install [--root <dir>]
  launch   [--version 1.21.1] [--root <dir>] [--java <path>]
           [--username <name>] [--memory <mb>] [--width <px>] [--height <px>]
           [--server <host:port>] [--game-dir <dir>] [--online]
           [--client-id <azure-app-id>] [--dry-run]
  pack inspect <file.mrpack|zip>
  pack install <file.mrpack|zip> [--root <dir>] [--curseforge-api-key <key>]
  pack export [--root <dir>] --output <file.mrpack> [--name <name>] [--version <ver>]
              [--minecraft 1.21.1] [--loader <kind>] [--loader-version <ver>]
              [--include-user-files]
  server status <host:port>
  server sync <host:port> [--root <dir>] [--manifest <url>]
  server update <host:port> [--root <dir>] [--manifest <url>]
  run      same as launch

Defaults:
  version: 1.21.1
  root:    .minecraft-test
  java:    MOSSBRIDGE_JAVA, JAVA_HOME, managed runtime, Windows registry,
           common install directories, PATH
  auth:    --client-id or MOSSBRIDGE_MS_CLIENT_ID
"#
    );
}
