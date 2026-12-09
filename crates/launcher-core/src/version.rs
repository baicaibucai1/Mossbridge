use crate::arguments::{OsContext, rules_allow};
use crate::http;
use crate::paths::GamePaths;
use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::thread;

pub const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const ASSET_BASE_URL: &str = "https://resources.download.minecraft.net";

#[derive(Debug, Deserialize)]
struct VersionManifest {
    versions: Vec<VersionSummary>,
}

#[derive(Debug, Deserialize)]
struct VersionSummary {
    id: String,
    url: String,
    sha1: Option<String>,
}

#[derive(Debug, Clone)]
pub struct InstalledVersion {
    pub id: String,
    pub version_json: Value,
    pub client_jar: PathBuf,
    pub classpath: Vec<PathBuf>,
    pub natives_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub asset_index_id: String,
    pub logging_config: Option<PathBuf>,
    pub required_java_major: u64,
}

pub fn install_version(
    client: &Client,
    paths: &GamePaths,
    version_id: &str,
) -> Result<InstalledVersion> {
    paths.ensure()?;
    validate_version_id(version_id)?;

    println!("Fetching Mojang version manifest...");
    let manifest: VersionManifest =
        http::get_json(client, VERSION_MANIFEST_URL).context("fetch Mojang version manifest")?;
    let summary = manifest
        .versions
        .iter()
        .find(|version| version.id == version_id)
        .with_context(|| format!("Minecraft version {version_id} not found"))?;

    let version_json_path = paths.version_json(version_id);
    println!("Downloading version metadata for {version_id}...");
    http::download_if_needed(
        client,
        &summary.url,
        &version_json_path,
        summary.sha1.as_deref(),
        None,
    )?;
    let version_json: Value = serde_json::from_reader(
        File::open(&version_json_path)
            .with_context(|| format!("open {}", version_json_path.display()))?,
    )
    .context("parse version JSON")?;

    prepare_version_json(
        client,
        paths,
        version_id,
        version_id,
        version_json,
        paths.version_jar(version_id),
    )
}

pub fn prepare_local_version(
    client: &Client,
    paths: &GamePaths,
    version_id: &str,
) -> Result<InstalledVersion> {
    paths.ensure()?;
    validate_version_id(version_id)?;
    let (version_json, base_version) = load_merged_version(paths, version_id)?;
    prepare_version_json(
        client,
        paths,
        version_id,
        &base_version,
        version_json,
        paths.version_jar(version_id),
    )
}

fn prepare_version_json(
    client: &Client,
    paths: &GamePaths,
    version_id: &str,
    client_jar_version: &str,
    version_json: Value,
    client_jar: PathBuf,
) -> Result<InstalledVersion> {
    validate_version_id(client_jar_version)?;
    let required_java_major = version_json
        .get("javaVersion")
        .and_then(|value| value.get("majorVersion"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let client_download = version_json
        .get("downloads")
        .and_then(|value| value.get("client"))
        .context("version JSON has no client download")?;
    let client_url = required_str(client_download, "url")?;
    let client_sha1 = client_download.get("sha1").and_then(Value::as_str);
    let client_size = client_download.get("size").and_then(Value::as_u64);
    let base_client_jar = paths.version_jar(client_jar_version);
    if base_client_jar != client_jar {
        if !base_client_jar.is_file() {
            println!("Downloading base client jar...");
            http::download_if_needed(
                client,
                client_url,
                &base_client_jar,
                client_sha1,
                client_size,
            )?;
        }
        if !client_jar.is_file() {
            if let Some(parent) = client_jar.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("创建版本目录 {} 失败", parent.display()))?;
            }
            if fs::hard_link(&base_client_jar, &client_jar).is_err() {
                fs::copy(&base_client_jar, &client_jar).with_context(|| {
                    format!(
                        "复制客户端 jar {} 到 {} 失败",
                        base_client_jar.display(),
                        client_jar.display()
                    )
                })?;
            }
        }
    }
    println!("Downloading client jar...");
    http::download_if_needed(client, client_url, &client_jar, client_sha1, client_size)?;

    let asset_index = version_json
        .get("assetIndex")
        .context("version JSON has no assetIndex")?;
    let asset_index_id = asset_index
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| version_json.get("assets").and_then(Value::as_str))
        .context("assetIndex has no id")?
        .to_string();
    let asset_index_path = paths
        .asset_indexes_dir()
        .join(format!("{asset_index_id}.json"));
    println!("Downloading asset index {asset_index_id}...");
    http::download_if_needed(
        client,
        required_str(asset_index, "url")?,
        &asset_index_path,
        asset_index.get("sha1").and_then(Value::as_str),
        asset_index.get("size").and_then(Value::as_u64),
    )?;
    let asset_index_json: Value = serde_json::from_reader(
        File::open(&asset_index_path)
            .with_context(|| format!("open {}", asset_index_path.display()))?,
    )
    .context("parse asset index")?;
    download_assets(client, paths, &asset_index_json)?;

    let libraries = version_json
        .get("libraries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let natives_dir = paths.natives_dir(version_id);
    fs::create_dir_all(&natives_dir)
        .with_context(|| format!("create natives directory {}", natives_dir.display()))?;

    let os = OsContext::default();
    let features = HashMap::new();
    let mut classpath = Vec::new();

    println!("Downloading {} libraries...", libraries.len());
    for (index, library) in libraries.iter().enumerate() {
        if !rules_allow(library.get("rules"), &features, &os) {
            continue;
        }

        if let Some(path) = download_library(client, paths, library)? {
            classpath.push(path);
        }

        if let Some(classifier) = library
            .get("natives")
            .and_then(|value| value.get("windows"))
            .and_then(Value::as_str)
        {
            let classifier = classifier.replace("${arch}", "64");
            if let Some(artifact) = library
                .get("downloads")
                .and_then(|value| value.get("classifiers"))
                .and_then(|value| value.get(&classifier))
            {
                let path = download_artifact(client, paths, artifact)?;
                extract_natives(&path, &natives_dir)?;
            }
        }

        if index % 20 == 0 {
            println!("libraries {}/{}", index, libraries.len());
        }
    }
    classpath.push(client_jar.clone());

    let logging_config = download_logging(client, paths, &version_json)?;

    println!(
        "Ready: {version_id}, Java {required_java_major}+, {} classpath entries",
        classpath.len()
    );

    Ok(InstalledVersion {
        id: version_id.to_string(),
        version_json,
        client_jar,
        classpath,
        natives_dir,
        assets_dir: paths.assets_dir(),
        asset_index_id,
        logging_config,
        required_java_major,
    })
}

fn load_merged_version(paths: &GamePaths, version_id: &str) -> Result<(Value, String)> {
    let mut visiting = HashSet::new();
    load_merged_version_inner(paths, version_id, &mut visiting, 0)
}

fn load_merged_version_inner(
    paths: &GamePaths,
    version_id: &str,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Result<(Value, String)> {
    if depth > 8 {
        bail!("版本继承链超过 8 层：{version_id}");
    }
    validate_version_id(version_id)?;
    if !visiting.insert(version_id.to_string()) {
        bail!("版本继承链出现循环：{version_id}");
    }

    let path = paths.version_json(version_id);
    let version_json: Value = serde_json::from_reader(
        File::open(&path).with_context(|| format!("打开版本元数据 {} 失败", path.display()))?,
    )
    .with_context(|| format!("解析版本元数据 {} 失败", path.display()))?;

    let result = if let Some(parent_id) = version_json
        .get("inheritsFrom")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let (parent_json, base_version) =
            load_merged_version_inner(paths, parent_id, visiting, depth + 1)?;
        (merge_version_json(parent_json, version_json), base_version)
    } else {
        (version_json, version_id.to_string())
    };

    visiting.remove(version_id);
    Ok(result)
}

fn merge_version_json(parent: Value, child: Value) -> Value {
    let Some(mut merged) = parent.as_object().cloned() else {
        return child;
    };
    let Some(child) = child.as_object() else {
        return Value::Object(merged);
    };

    for (key, value) in child {
        match key.as_str() {
            "inheritsFrom" => {}
            "libraries" => {
                merged.insert(
                    key.clone(),
                    merge_libraries(merged.get(key).and_then(Value::as_array), value.as_array()),
                );
            }
            "arguments" => {
                merged.insert(
                    key.clone(),
                    merge_arguments(merged.get(key), value.as_object()),
                );
            }
            _ => {
                merged.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(merged)
}

fn merge_libraries(parent: Option<&Vec<Value>>, child: Option<&Vec<Value>>) -> Value {
    let mut libraries = parent.cloned().unwrap_or_default();
    let mut positions = HashMap::new();
    for (index, library) in libraries.iter().enumerate() {
        if let Some(name) = library.get("name").and_then(Value::as_str) {
            positions.insert(name.to_string(), index);
        }
    }

    for library in child.into_iter().flatten() {
        if let Some(name) = library.get("name").and_then(Value::as_str)
            && let Some(index) = positions.get(name).copied()
        {
            libraries[index] = library.clone();
            continue;
        }
        if let Some(name) = library.get("name").and_then(Value::as_str) {
            positions.insert(name.to_string(), libraries.len());
        }
        libraries.push(library.clone());
    }
    Value::Array(libraries)
}

fn merge_arguments(
    parent: Option<&Value>,
    child: Option<&serde_json::Map<String, Value>>,
) -> Value {
    let mut merged = parent
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(child) = child else {
        return Value::Object(merged);
    };

    for (key, value) in child {
        if matches!(key.as_str(), "game" | "jvm") {
            let mut arguments = merged
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(extra) = value.as_array() {
                arguments.extend(extra.iter().cloned());
            }
            merged.insert(key.clone(), Value::Array(arguments));
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

fn validate_version_id(version_id: &str) -> Result<()> {
    if version_id.is_empty()
        || version_id.len() > 128
        || version_id == "."
        || version_id == ".."
        || !version_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'+'))
    {
        bail!("非法版本目录名：{version_id}");
    }
    Ok(())
}

fn download_artifact(client: &Client, paths: &GamePaths, artifact: &Value) -> Result<PathBuf> {
    let path = required_str(artifact, "path")?;
    let destination = paths.libraries_dir().join(path);
    let url = artifact
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let expected_sha1 = artifact.get("sha1").and_then(Value::as_str);
    if url.is_empty() {
        if !destination.is_file() {
            bail!(
                "运行库缺少下载地址，且本地文件不存在：{}",
                destination.display()
            );
        }
        if let Some(expected) = expected_sha1 {
            let actual = http::sha1_file(&destination)?;
            if !actual.eq_ignore_ascii_case(expected) {
                bail!(
                    "运行库 SHA-1 不匹配：{}（期望 {}，实际 {}）",
                    destination.display(),
                    expected,
                    actual
                );
            }
        }
        return Ok(destination);
    }
    http::download_if_needed(
        client,
        url,
        &destination,
        expected_sha1,
        artifact.get("size").and_then(Value::as_u64),
    )?;
    Ok(destination)
}

fn download_library(
    client: &Client,
    paths: &GamePaths,
    library: &Value,
) -> Result<Option<PathBuf>> {
    if let Some(artifact) = library
        .get("downloads")
        .and_then(|value| value.get("artifact"))
    {
        return download_artifact(client, paths, artifact).map(Some);
    }

    let Some(name) = library.get("name").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(relative) = maven_relative_path(name)? else {
        return Ok(None);
    };
    let base = library
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("https://libraries.minecraft.net/");
    let url = reqwest::Url::parse(base).with_context(|| format!("无效的 Maven 地址：{base}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        bail!("Maven 地址必须是 HTTP(S)：{base}");
    }
    let artifact_url = format!("{}/{}", base.trim_end_matches('/'), relative);
    let destination = paths.libraries_dir().join(&relative);
    let sha1 = match library.get("sha1").and_then(Value::as_str) {
        Some(value) => validate_checksum(value, 40, "library SHA-1")?,
        None => fetch_maven_sha1(client, &artifact_url)?,
    };
    http::download_if_needed(
        client,
        &artifact_url,
        &destination,
        Some(&sha1),
        library.get("size").and_then(Value::as_u64),
    )?;
    Ok(Some(destination))
}

fn fetch_maven_sha1(client: &Client, artifact_url: &str) -> Result<String> {
    let url = format!("{artifact_url}.sha1");
    let response = client
        .get(&url)
        .send()
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("Maven 校验文件不可用：{url}"))?;
    let text = response.text().context("读取 Maven SHA-1 失败")?;
    let value = text
        .split_whitespace()
        .next()
        .context("Maven SHA-1 文件为空")?;
    validate_checksum(value, 40, "Maven SHA-1")
}

fn validate_checksum(value: &str, length: usize, label: &str) -> Result<String> {
    let value = value.trim().to_ascii_lowercase();
    if value.len() != length || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("{label} 格式无效");
    }
    Ok(value)
}

fn maven_relative_path(name: &str) -> Result<Option<String>> {
    let (coordinates, extension) = match name.split_once('@') {
        Some((coordinates, extension)) => (coordinates, extension),
        None => (name, "jar"),
    };
    let parts = coordinates.split(':').collect::<Vec<_>>();
    if !(3..=4).contains(&parts.len()) {
        return Ok(None);
    }
    let group = parts[0];
    let artifact = parts[1];
    let version = parts[2];
    let classifier = parts.get(3).copied();
    for (value, label) in [
        (group, "Maven group"),
        (artifact, "Maven artifact"),
        (version, "Maven version"),
        (extension, "Maven extension"),
    ] {
        validate_maven_component(value, label)?;
    }
    if let Some(classifier) = classifier {
        validate_maven_component(classifier, "Maven classifier")?;
    }
    for part in group.split('.') {
        validate_maven_component(part, "Maven group segment")?;
    }
    let group_path = group.replace('.', "/");
    let mut file = format!("{artifact}-{version}");
    if let Some(classifier) = classifier {
        file.push('-');
        file.push_str(classifier);
    }
    file.push('.');
    file.push_str(extension);
    Ok(Some(format!("{group_path}/{artifact}/{version}/{file}")))
}

fn validate_maven_component(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.len() > 128
        || value
            .bytes()
            .any(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'-' | b'_' | b'+'))
    {
        bail!("{label} 格式无效：{value}");
    }
    Ok(())
}

fn download_assets(client: &Client, paths: &GamePaths, index: &Value) -> Result<()> {
    let objects = index
        .get("objects")
        .and_then(Value::as_object)
        .context("asset index has no objects")?;

    let mut unique = HashMap::<String, u64>::new();
    for object in objects.values() {
        let hash = required_str(object, "hash")?;
        if hash.len() < 2 {
            bail!("invalid asset hash: {hash}");
        }
        let size = object
            .get("size")
            .and_then(Value::as_u64)
            .context("asset object has no size")?;
        unique.entry(hash.to_string()).or_insert(size);
    }

    let assets = unique.into_iter().collect::<Vec<_>>();
    let total = assets.len();
    println!("Downloading {total} unique asset objects with 4 workers...");
    let next = Arc::new(AtomicUsize::new(0));
    let completed = Arc::new(AtomicUsize::new(0));
    let worker_count = 4.min(total.max(1));
    let mut handles = Vec::with_capacity(worker_count);

    for _ in 0..worker_count {
        let client = client.clone();
        let paths = paths.clone();
        let assets = assets.clone();
        let next = Arc::clone(&next);
        let completed = Arc::clone(&completed);

        handles.push(thread::spawn(move || -> Result<()> {
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= assets.len() {
                    break;
                }
                let (hash, size) = &assets[index];
                let prefix = &hash[..2];
                let destination = paths.asset_objects_dir().join(prefix).join(hash);
                let url = format!("{ASSET_BASE_URL}/{prefix}/{hash}");
                http::download_if_needed(&client, &url, &destination, Some(hash), Some(*size))?;

                let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                if done.checked_rem(200) == Some(0) || done == total {
                    println!("assets {done}/{total}");
                }
            }
            Ok(())
        }));
    }

    for handle in handles {
        match handle.join() {
            Ok(result) => result?,
            Err(_) => bail!("asset download worker panicked"),
        }
    }
    Ok(())
}

fn download_logging(
    client: &Client,
    paths: &GamePaths,
    version_json: &Value,
) -> Result<Option<PathBuf>> {
    let Some(file) = version_json
        .get("logging")
        .and_then(|value| value.get("client"))
        .and_then(|value| value.get("file"))
    else {
        return Ok(None);
    };

    let id = required_str(file, "id")?;
    let filename = id
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .context("invalid logging config id")?;
    let destination = paths.log_configs_dir().join(filename);
    http::download_if_needed(
        client,
        required_str(file, "url")?,
        &destination,
        file.get("sha1").and_then(Value::as_str),
        file.get("size").and_then(Value::as_u64),
    )?;
    Ok(Some(destination))
}

fn extract_natives(archive_path: &Path, destination: &Path) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("open native archive {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("read native archive {}", archive_path.display()))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .with_context(|| format!("read entry {index} from {}", archive_path.display()))?;
        let name = entry.name().to_string();
        if name.ends_with('/') || name.starts_with("META-INF/") {
            continue;
        }

        let relative = Path::new(&name);
        if relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        {
            bail!("unsafe native archive path: {name}");
        }

        let output = destination.join(relative);
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output_file =
            File::create(&output).with_context(|| format!("create native {}", output.display()))?;
        io::copy(&mut entry, &mut output_file)?;
    }

    Ok(())
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .with_context(|| format!("missing string field {key}"))
}

#[cfg(test)]
mod tests {
    use super::{maven_relative_path, merge_version_json, validate_version_id};
    use serde_json::json;

    #[test]
    fn merges_loader_version_with_its_parent() {
        let parent = json!({
            "id": "1.21.1",
            "mainClass": "net.minecraft.client.main.Main",
            "downloads": { "client": { "url": "https://example.invalid/client.jar" } },
            "arguments": {
                "jvm": ["-cp", "${classpath}"],
                "game": ["--username", "${auth_player_name}"]
            },
            "libraries": [
                { "name": "example:parent:1" },
                { "name": "example:shared:1", "marker": "parent" }
            ]
        });
        let child = json!({
            "id": "neoforge-21.1.268",
            "inheritsFrom": "1.21.1",
            "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
            "arguments": {
                "jvm": ["-DlibraryDirectory=${library_directory}"],
                "game": ["--launchTarget", "forgeclient"]
            },
            "libraries": [
                { "name": "example:shared:1", "marker": "child" },
                { "name": "example:loader:2" }
            ]
        });

        let merged = merge_version_json(parent, child);
        assert_eq!(merged["id"], "neoforge-21.1.268");
        assert_eq!(
            merged["mainClass"],
            "cpw.mods.bootstraplauncher.BootstrapLauncher"
        );
        assert!(merged.get("inheritsFrom").is_none());
        assert_eq!(
            merged["downloads"]["client"]["url"],
            "https://example.invalid/client.jar"
        );
        let libraries = merged["libraries"].as_array().unwrap();
        assert_eq!(libraries.len(), 3);
        assert_eq!(libraries[1]["marker"], "child");
        assert_eq!(libraries[2]["name"], "example:loader:2");
        assert_eq!(merged["arguments"]["jvm"].as_array().unwrap().len(), 3);
        assert_eq!(merged["arguments"]["game"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn rejects_version_directory_traversal() {
        assert!(validate_version_id("neoforge-21.1.268").is_ok());
        assert!(validate_version_id("../outside").is_err());
        assert!(validate_version_id("a/b").is_err());
        assert!(validate_version_id("").is_err());
    }

    #[test]
    fn resolves_fabric_and_quilt_maven_coordinates() {
        assert_eq!(
            maven_relative_path("net.fabricmc:fabric-loader:0.16.14").unwrap(),
            Some("net/fabricmc/fabric-loader/0.16.14/fabric-loader-0.16.14.jar".to_string())
        );
        assert_eq!(
            maven_relative_path("org.quiltmc:quilt-loader:0.30.2").unwrap(),
            Some("org/quiltmc/quilt-loader/0.30.2/quilt-loader-0.30.2.jar".to_string())
        );
        assert_eq!(
            maven_relative_path("net.fabricmc:fabric-loader:0.16.14:src@zip").unwrap(),
            Some("net/fabricmc/fabric-loader/0.16.14/fabric-loader-0.16.14-src.zip".to_string())
        );
        assert_eq!(maven_relative_path("missing-parts").unwrap(), None);
        assert!(maven_relative_path("net.fabricmc:fabric-loader:../bad").is_err());
    }
}
