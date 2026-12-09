use anyhow::{Context, Result, bail};
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const MAX_SCAN_DEPTH: usize = 6;
const JAVA_VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_JAVA_VERSION_OUTPUT: usize = 64 * 1024;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JavaRuntime {
    pub path: PathBuf,
    pub version: String,
    pub major: u32,
}

pub fn detect_java(additional_roots: &[PathBuf], minimum_major: u32) -> Result<JavaRuntime> {
    let mut rejected = Vec::new();

    for candidate in priority_candidates(additional_roots) {
        if let Some(runtime) = try_candidate(&candidate, minimum_major, &mut rejected) {
            return Ok(runtime);
        }
    }
    for candidate in system_candidates() {
        if let Some(runtime) = try_candidate(&candidate, minimum_major, &mut rejected) {
            return Ok(runtime);
        }
    }

    let detail = if rejected.is_empty() {
        "no java executable was found".to_string()
    } else {
        rejected.join("; ")
    };
    bail!("Java {minimum_major}+ was not found ({detail})")
}

fn try_candidate(
    candidate: &Path,
    minimum_major: u32,
    rejected: &mut Vec<String>,
) -> Option<JavaRuntime> {
    if !candidate.is_file() {
        return None;
    }

    match inspect_java(candidate) {
        Ok(runtime) if runtime.major >= minimum_major => Some(runtime),
        Ok(runtime) => {
            rejected.push(format!(
                "{} uses Java {}, need {minimum_major}+",
                runtime.path.display(),
                runtime.major
            ));
            None
        }
        Err(error) => {
            rejected.push(format!("{}: {error:#}", candidate.display()));
            None
        }
    }
}

pub fn inspect_java(path: &Path) -> Result<JavaRuntime> {
    let mut command = Command::new(path);
    command
        .arg("-version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console_window(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("run {} -version", path.display()))?;
    let started = Instant::now();
    loop {
        if child
            .try_wait()
            .with_context(|| format!("wait for {} -version", path.display()))?
            .is_some()
        {
            break;
        }
        if started.elapsed() >= JAVA_VERSION_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "{} -version timed out after {} seconds",
                path.display(),
                JAVA_VERSION_TIMEOUT.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    let output = child
        .wait_with_output()
        .with_context(|| format!("collect {} -version output", path.display()))?;
    if output.stdout.len() + output.stderr.len() > MAX_JAVA_VERSION_OUTPUT {
        bail!("{} -version produced too much output", path.display());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let text = if stderr.trim().is_empty() {
        stdout.as_ref()
    } else {
        stderr.as_ref()
    };
    let (version, major) = parse_java_version(text)
        .with_context(|| format!("parse Java version from {}", path.display()))?;

    if !output.status.success() {
        bail!("{} -version exited with {}", path.display(), output.status);
    }

    Ok(JavaRuntime {
        path: path.to_path_buf(),
        version,
        major,
    })
}

fn priority_candidates(additional_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(explicit) =
        env::var_os("MOSSBRIDGE_JAVA").or_else(|| env::var_os("MC_LAUNCHER_JAVA"))
    {
        let explicit = PathBuf::from(explicit);
        candidates.push(if explicit.is_dir() {
            explicit.join("bin").join(java_executable())
        } else {
            explicit
        });
    }

    // Managed runtimes live outside game instances so modpack overrides cannot
    // place an executable in the Java discovery path.
    for root in additional_roots {
        find_java_recursive(root, 0, &mut candidates);
    }

    deduplicate_paths(candidates)
}

fn system_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(java_home) = env::var_os("JAVA_HOME") {
        candidates.push(PathBuf::from(java_home).join("bin").join(java_executable()));
    }

    #[cfg(windows)]
    {
        for java_home in registry_java_homes() {
            candidates.push(java_home.join("bin").join(java_executable()));
        }
        for root in common_java_roots() {
            find_java_recursive(&root, 0, &mut candidates);
        }
    }

    if let Some(path) = env::var_os("PATH") {
        for directory in env::split_paths(&path) {
            candidates.push(directory.join(java_executable()));
        }
    }

    deduplicate_paths(candidates)
}

fn find_java_recursive(directory: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }

    let direct = directory.join("bin").join(java_executable());
    if direct.is_file() {
        found.push(direct);
        return;
    }

    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut directories = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            directories.push(path);
        } else if file_type.is_file()
            && path.file_name().and_then(|name| name.to_str()) == Some(java_executable())
        {
            found.push(path);
        }
    }

    directories.sort();
    for directory in directories {
        find_java_recursive(&directory, depth + 1, found);
    }
}

#[cfg(windows)]
fn registry_java_homes() -> Vec<PathBuf> {
    const KEYS: &[&str] = &[
        r"HKLM\SOFTWARE\JavaSoft",
        r"HKLM\SOFTWARE\Eclipse Adoptium",
        r"HKLM\SOFTWARE\Microsoft",
        r"HKLM\SOFTWARE\WOW6432Node\JavaSoft",
        r"HKLM\SOFTWARE\WOW6432Node\Eclipse Adoptium",
        r"HKCU\SOFTWARE\JavaSoft",
        r"HKCU\SOFTWARE\Eclipse Adoptium",
        r"HKCU\SOFTWARE\Microsoft",
    ];

    let mut homes = Vec::new();
    for key in KEYS {
        let mut command = Command::new("reg");
        command.args(["query", key, "/s"]);
        hide_console_window(&mut command);
        let Ok(output) = command.output() else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        homes.extend(parse_registry_java_homes(&text));
    }

    deduplicate_paths(homes)
}

#[cfg(windows)]
fn parse_registry_java_homes(output: &str) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("HKEY_") {
            continue;
        }
        let Some(marker) = line.find("REG_EXPAND_SZ").or_else(|| line.find("REG_SZ")) else {
            continue;
        };
        let marker_len = if line[marker..].starts_with("REG_EXPAND_SZ") {
            "REG_EXPAND_SZ".len()
        } else {
            "REG_SZ".len()
        };
        let value = line[marker + marker_len..].trim();
        if value.is_empty() {
            continue;
        }
        let home = PathBuf::from(expand_windows_environment(value));
        if home.join("bin").join(java_executable()).is_file() {
            homes.push(home);
        }
    }
    homes
}

#[cfg(windows)]
fn common_java_roots() -> Vec<PathBuf> {
    const MARKERS: &[&str] = &[
        "java", "jdk", "jre", "temurin", "adoptium", "corretto", "zulu", "liberica", "graal",
        "semeru",
    ];

    let mut bases = Vec::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(path) = env::var_os(key) {
            bases.push(PathBuf::from(path));
        }
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        bases.push(PathBuf::from(local).join("Programs"));
    }
    if let Some(profile) = env::var_os("USERPROFILE") {
        bases.push(PathBuf::from(&profile).join(".jdks"));
    }
    if let Some(app_data) = env::var_os("APPDATA") {
        bases.push(PathBuf::from(app_data).join(".minecraft").join("runtime"));
    }

    let mut roots = Vec::new();
    for base in bases {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if MARKERS.iter().any(|marker| name.contains(marker)) {
                roots.push(entry.path());
            }
        }
    }
    deduplicate_paths(roots)
}

#[cfg(windows)]
fn expand_windows_environment(value: &str) -> String {
    let mut expanded = String::new();
    let mut remaining = value;
    while let Some(start) = remaining.find('%') {
        expanded.push_str(&remaining[..start]);
        let after_start = &remaining[start + 1..];
        let Some(end) = after_start.find('%') else {
            expanded.push_str(&remaining[start..]);
            return expanded;
        };
        let name = &after_start[..end];
        if name.is_empty() {
            expanded.push('%');
        } else if let Some(replacement) = env::var_os(name) {
            expanded.push_str(&replacement.to_string_lossy());
        } else {
            expanded.push('%');
            expanded.push_str(name);
            expanded.push('%');
        }
        remaining = &after_start[end + 1..];
    }
    expanded.push_str(remaining);
    expanded
}

#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}

fn deduplicate_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut unique = Vec::new();
    for path in paths {
        if !unique.iter().any(|existing| existing == &path) {
            unique.push(path);
        }
    }
    unique
}

fn java_executable() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

fn parse_java_version(output: &str) -> Option<(String, u32)> {
    let version = output.lines().find_map(|line| {
        let marker = "version \"";
        let start = line.find(marker)? + marker.len();
        let end = line[start..].find('"')?;
        Some(line[start..start + end].to_string())
    })?;
    let numeric = version.split(['+', '-']).next()?;
    let mut parts = numeric
        .split('.')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u32>().ok());
    let first = parts.next()?;
    let major = if first == 1 { parts.next()? } else { first };
    Some((version, major))
}

#[cfg(test)]
mod tests {
    use super::parse_java_version;
    #[cfg(windows)]
    use super::parse_registry_java_homes;
    #[cfg(windows)]
    use std::fs;
    #[cfg(windows)]
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_modern_java_version() {
        let text = r#"openjdk version "21.0.13" 2026-01-20 LTS"#;
        assert_eq!(parse_java_version(text), Some(("21.0.13".to_string(), 21)));
    }

    #[test]
    fn parses_legacy_java_version() {
        let text = r#"java version "1.8.0_452""#;
        assert_eq!(parse_java_version(text), Some(("1.8.0_452".to_string(), 8)));
    }

    #[cfg(windows)]
    #[test]
    fn parses_registry_homes_with_existing_java_executable() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let home = std::env::temp_dir().join(format!(
            "mossbridge-java-registry-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(home.join("bin").join("java.exe"), b"test").unwrap();
        let output = format!(
            "    JavaHome    REG_EXPAND_SZ    {}\n",
            home.to_string_lossy()
        );

        let homes = parse_registry_java_homes(&output);
        assert_eq!(homes, vec![home.clone()]);
        fs::remove_dir_all(home).unwrap();
    }
}
