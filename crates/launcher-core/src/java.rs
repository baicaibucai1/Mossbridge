use anyhow::{Context, Result, bail};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_SCAN_DEPTH: usize = 6;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JavaRuntime {
    pub path: PathBuf,
    pub version: String,
    pub major: u32,
}

pub fn detect_java(additional_roots: &[PathBuf], minimum_major: u32) -> Result<JavaRuntime> {
    let mut rejected = Vec::new();

    for candidate in candidate_paths(additional_roots) {
        if !candidate.is_file() {
            continue;
        }

        match inspect_java(&candidate) {
            Ok(runtime) if runtime.major >= minimum_major => return Ok(runtime),
            Ok(runtime) => rejected.push(format!(
                "{} uses Java {}, need {minimum_major}+",
                runtime.path.display(),
                runtime.major
            )),
            Err(error) => rejected.push(format!("{}: {error:#}", candidate.display())),
        }
    }

    let detail = if rejected.is_empty() {
        "no java executable was found".to_string()
    } else {
        rejected.join("; ")
    };
    bail!("Java {minimum_major}+ was not found ({detail})")
}

pub fn inspect_java(path: &Path) -> Result<JavaRuntime> {
    let output = Command::new(path)
        .arg("-version")
        .output()
        .with_context(|| format!("run {} -version", path.display()))?;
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

fn candidate_paths(additional_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(explicit) =
        env::var_os("MOSSBRIDGE_JAVA").or_else(|| env::var_os("MC_LAUNCHER_JAVA"))
    {
        candidates.push(PathBuf::from(explicit));
    }

    if let Some(java_home) = env::var_os("JAVA_HOME") {
        candidates.push(PathBuf::from(java_home).join("bin").join(java_executable()));
    }

    if let Some(path) = env::var_os("PATH") {
        for directory in env::split_paths(&path) {
            candidates.push(directory.join(java_executable()));
        }
    }

    for root in additional_roots {
        find_java_recursive(root, 0, &mut candidates);
    }

    deduplicate_paths(candidates)
}

fn find_java_recursive(directory: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }

    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut directories = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            directories.push(path);
        } else if path.is_file()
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
    let version = output.split('"').nth(1).map(str::to_string).or_else(|| {
        output
            .lines()
            .find_map(|line| line.split_whitespace().find(|part| part.contains('.')))
            .map(|part| part.trim_matches('"').to_string())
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
}
