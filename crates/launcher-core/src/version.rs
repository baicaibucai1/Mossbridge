use crate::arguments::{OsContext, rules_allow};
use crate::http;
use crate::paths::GamePaths;
use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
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
    let client_jar = paths.version_jar(version_id);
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

        if let Some(artifact) = library
            .get("downloads")
            .and_then(|value| value.get("artifact"))
        {
            let path = download_artifact(client, paths, artifact)?;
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

fn download_artifact(client: &Client, paths: &GamePaths, artifact: &Value) -> Result<PathBuf> {
    let path = required_str(artifact, "path")?;
    let destination = paths.libraries_dir().join(path);
    http::download_if_needed(
        client,
        required_str(artifact, "url")?,
        &destination,
        artifact.get("sha1").and_then(Value::as_str),
        artifact.get("size").and_then(Value::as_u64),
    )?;
    Ok(destination)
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
