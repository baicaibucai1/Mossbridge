use crate::args::ServeOptions;
use anyhow::{Context, Result};
use mossbridge_protocol::{
    MAX_PACK_BYTES, MAX_PACK_CATALOG_ENTRIES, PACK_CATALOG_SCHEMA_VERSION, PackCatalog,
    PackCatalogEntry, ServerManifest, validate_pack_catalog,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

const MANIFEST_NAME: &str = "manifest.json";
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_TARGET_BYTES: usize = 4 * 1024;
const SERVER_VERSION: &str = "MossbridgeUpdate/0.2";
const PACK_CATALOG_PATH: &str = "/v1/packs";
const MAX_CONNECTIONS: usize = 64;
static ACTIVE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug)]
struct ServeState {
    root: PathBuf,
    catalog: Arc<PackCatalog>,
    pack_paths: Arc<HashMap<String, PathBuf>>,
    pack_root: Option<PathBuf>,
    access_key: Option<Arc<str>>,
}

pub fn serve(options: &ServeOptions) -> Result<()> {
    let root = fs::canonicalize(&options.root).with_context(|| {
        format!(
            "publish directory does not exist: {}",
            options.root.display()
        )
    })?;
    let manifest_text = fs::read_to_string(root.join(MANIFEST_NAME))
        .with_context(|| format!("manifest not found in {}", root.display()))?;
    let manifest: ServerManifest =
        serde_json::from_str(&manifest_text).context("parse publish manifest")?;
    let listener = TcpListener::bind((options.bind.as_str(), options.port))
        .with_context(|| format!("bind {}:{}", options.bind, options.port))?;
    let address = listener.local_addr().context("read server address")?;
    let state = load_state(
        root,
        options.packs_dir.as_deref(),
        options.access_key.clone(),
        manifest.server.clone(),
    )?;
    println!(
        "serving {} {} on http://{address}",
        manifest.name, manifest.pack_version
    );
    println!("revision: {}", manifest.revision);
    println!("root: {}", state.root.display());
    println!("packs: {}", state.catalog.packs.len());
    println!(
        "pack auth: {}",
        if state.access_key.is_some() {
            "bearer"
        } else {
            "disabled"
        }
    );

    let stop = Arc::new(AtomicBool::new(false));
    serve_listener(listener, state, stop)
}

fn load_state(
    root: PathBuf,
    packs_dir: Option<&Path>,
    access_key: Option<String>,
    server: Option<String>,
) -> Result<ServeState> {
    let root = fs::canonicalize(&root)
        .with_context(|| format!("resolve publish directory {}", root.display()))?;
    let packs_dir = packs_dir
        .map(|directory| {
            fs::canonicalize(directory)
                .with_context(|| format!("resolve pack directory {}", directory.display()))
        })
        .transpose()?;
    if let Some(directory) = &packs_dir
        && directory.starts_with(&root)
    {
        anyhow::bail!(
            "pack directory must be outside the publish directory to keep authenticated packs private"
        );
    }
    let (catalog, pack_paths) = build_pack_catalog(packs_dir.as_deref(), server)?;
    Ok(ServeState {
        root,
        catalog: Arc::new(catalog),
        pack_paths: Arc::new(pack_paths),
        pack_root: packs_dir,
        access_key: access_key.map(Arc::from),
    })
}

fn serve_listener(listener: TcpListener, state: ServeState, stop: Arc<AtomicBool>) -> Result<()> {
    listener
        .set_nonblocking(true)
        .context("configure publish listener")?;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if ACTIVE_CONNECTIONS.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                    drop(stream);
                    continue;
                }
                let state = state.clone();
                let spawned = thread::Builder::new()
                    .name("mossbridge-http".to_string())
                    .spawn(move || {
                        let _active = ConnectionGuard;
                        if let Err(error) = handle_connection(stream, &state) {
                            eprintln!("request error: {error:#}");
                        }
                    });
                if let Err(error) = spawned {
                    ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
                    eprintln!("could not start request worker: {error}");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error).context("accept publish request"),
        }
    }
    Ok(())
}

struct ConnectionGuard;

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn handle_connection(mut stream: TcpStream, state: &ServeState) -> Result<()> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .context("set request timeout")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(60)))
        .context("set response timeout")?;

    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let read = stream.read(&mut buffer).context("read request")?;
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
        if request.len() > MAX_REQUEST_BYTES {
            send_error(&mut stream, 431, "request headers too large", false)?;
            return Ok(());
        }
        if request.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }

    let header_end = request.windows(4).position(|window| window == b"\r\n\r\n");
    let Some(header_end) = header_end else {
        send_error(&mut stream, 400, "invalid HTTP request", false)?;
        return Ok(());
    };
    let header = String::from_utf8_lossy(&request[..header_end]);
    let Some(request_line) = header.lines().next() else {
        send_error(&mut stream, 400, "missing request line", false)?;
        return Ok(());
    };
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        send_error(&mut stream, 400, "missing request method", false)?;
        return Ok(());
    };
    let Some(target) = parts.next() else {
        send_error(&mut stream, 400, "missing request target", false)?;
        return Ok(());
    };
    let include_body = method == "GET";
    if method != "GET" && method != "HEAD" {
        send_error(&mut stream, 405, "method not allowed", false)?;
        return Ok(());
    }
    if parts.next().is_none() || !target.starts_with('/') || target.len() > MAX_TARGET_BYTES {
        send_error(&mut stream, 400, "invalid request target", include_body)?;
        return Ok(());
    }

    let raw_path = target.split('?').next().unwrap_or(target);
    let Some(path) = percent_decode(raw_path) else {
        send_error(&mut stream, 400, "invalid request path", include_body)?;
        return Ok(());
    };
    if path == "/healthz" {
        send_response(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            b"{\"ok\":true}\n",
            "no-store",
            include_body,
        )?;
        return Ok(());
    }

    if path == PACK_CATALOG_PATH {
        if !is_authorized(&header, state.access_key.as_deref()) {
            send_unauthorized(&mut stream, include_body)?;
            return Ok(());
        }
        let body = serde_json::to_vec(&*state.catalog).context("serialize pack catalog")?;
        send_response(
            &mut stream,
            200,
            "OK",
            "application/json; charset=utf-8",
            &body,
            "no-store",
            include_body,
        )?;
        return Ok(());
    }

    if let Some(pack_id) = path
        .strip_prefix("/v1/packs/")
        .and_then(|rest| rest.strip_suffix("/download"))
    {
        if !is_authorized(&header, state.access_key.as_deref()) {
            send_unauthorized(&mut stream, include_body)?;
            return Ok(());
        }
        if !is_pack_id(pack_id) {
            send_error(&mut stream, 404, "not found", include_body)?;
            return Ok(());
        }
        let Some(pack_path) = state.pack_paths.get(pack_id) else {
            send_error(&mut stream, 404, "not found", include_body)?;
            return Ok(());
        };
        let Some(pack_path) = resolve_pack_file(state, pack_path) else {
            send_error(&mut stream, 404, "not found", include_body)?;
            return Ok(());
        };
        return send_file(
            &mut stream,
            &pack_path,
            "application/zip",
            "no-store",
            include_body,
        );
    }

    let Some(relative) = path.strip_prefix('/') else {
        send_error(&mut stream, 400, "invalid request path", include_body)?;
        return Ok(());
    };
    if relative.is_empty() || is_unsafe_relative(relative) {
        send_error(&mut stream, 404, "not found", include_body)?;
        return Ok(());
    }
    if !is_public_file(relative) {
        send_error(&mut stream, 404, "not found", include_body)?;
        return Ok(());
    }
    let Some(file_path) = resolve_file(&state.root, relative) else {
        send_error(&mut stream, 404, "not found", include_body)?;
        return Ok(());
    };

    let cache_control = if relative == MANIFEST_NAME {
        "no-cache"
    } else if relative.starts_with("files/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };
    send_file(
        &mut stream,
        &file_path,
        content_type(&file_path),
        cache_control,
        include_body,
    )
}

fn build_pack_catalog(
    packs_dir: Option<&Path>,
    server: Option<String>,
) -> Result<(PackCatalog, HashMap<String, PathBuf>)> {
    let mut packs = Vec::new();
    let mut paths = HashMap::new();
    let mut file_names = std::collections::HashSet::new();

    if let Some(directory) = packs_dir {
        let mut entries = fs::read_dir(directory)
            .with_context(|| format!("read pack directory {}", directory.display()))?
            .collect::<std::io::Result<Vec<_>>>()
            .with_context(|| format!("read pack directory {}", directory.display()))?;
        entries.sort_by_key(|entry| entry.file_name());

        for entry in entries {
            let file_type = entry
                .file_type()
                .with_context(|| format!("inspect pack {}", entry.path().display()))?;
            if file_type.is_symlink() {
                eprintln!(
                    "skipping symbolic link in pack directory: {}",
                    entry.path().display()
                );
                continue;
            }
            if !file_type.is_file() {
                continue;
            }

            let path = entry.path();
            let is_pack = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("mrpack"));
            if !is_pack {
                continue;
            }
            if packs.len() >= MAX_PACK_CATALOG_ENTRIES {
                eprintln!(
                    "skipping remaining packs: catalog limit is {MAX_PACK_CATALOG_ENTRIES} entries"
                );
                break;
            }

            let file_name = path
                .file_name()
                .and_then(|value| value.to_str())
                .with_context(|| format!("pack file name is not valid UTF-8: {}", path.display()))?
                .to_string();
            mossbridge_protocol::validate_relative_path(&file_name, "pack fileName", false)?;

            let name = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or(&file_name)
                .to_string();
            let metadata = entry
                .metadata()
                .with_context(|| format!("inspect pack {}", path.display()))?;
            if metadata.len() == 0 || metadata.len() > MAX_PACK_BYTES {
                eprintln!(
                    "skipping invalid pack size {} for {}",
                    metadata.len(),
                    path.display()
                );
                continue;
            }
            if name.trim().is_empty() || name.len() > 200 {
                eprintln!(
                    "skipping pack with an invalid display name: {}",
                    path.display()
                );
                continue;
            }
            if !file_names.insert(file_name.to_ascii_lowercase()) {
                eprintln!(
                    "skipping pack with a duplicate case-insensitive file name: {}",
                    path.display()
                );
                continue;
            }
            let sha256 = sha256_file(&path)?;
            let id = hex::encode(Sha256::digest(file_name.as_bytes()));
            let id = id[..16].to_string();

            if paths.insert(id.clone(), path.clone()).is_some() {
                anyhow::bail!("duplicate pack id generated for {file_name}");
            }
            packs.push(PackCatalogEntry {
                download_url: format!("/v1/packs/{id}/download"),
                id,
                name,
                file_name,
                size: metadata.len(),
                sha256,
            });
        }
    }

    packs.sort_by(|left, right| left.file_name.cmp(&right.file_name));
    let catalog = PackCatalog {
        schema_version: PACK_CATALOG_SCHEMA_VERSION,
        server,
        packs,
    };
    validate_pack_catalog(&catalog, "http://127.0.0.1/v1/packs")
        .context("generated pack catalog is invalid")?;
    Ok((catalog, paths))
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn is_authorized(header: &str, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    let Some(token) = bearer_token(header) else {
        return false;
    };
    constant_time_eq(token.as_bytes(), expected.as_bytes())
}

fn bearer_token(header: &str) -> Option<&str> {
    for line in header.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("authorization") {
            continue;
        }
        let mut parts = value.trim().splitn(2, char::is_whitespace);
        let scheme = parts.next()?;
        let token = parts.next()?.trim();
        if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
            return Some(token);
        }
    }
    None
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0_u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}

fn is_pack_id(value: &str) -> bool {
    (16..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn send_unauthorized(stream: &mut TcpStream, include_body: bool) -> Result<()> {
    let body = b"{\"error\":\"unauthorized\"}\n";
    let response = format!(
        "HTTP/1.1 401 Unauthorized\r\n\
         Server: {SERVER_VERSION}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         WWW-Authenticate: Bearer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\
         \r\n",
        body.len()
    );
    stream
        .write_all(response.as_bytes())
        .context("write unauthorized headers")?;
    if include_body {
        stream
            .write_all(body)
            .context("write unauthorized response body")?;
    }
    Ok(())
}

fn resolve_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let candidate = root.join(Path::new(relative));
    let canonical = fs::canonicalize(candidate).ok()?;
    if !canonical.starts_with(root) {
        return None;
    }
    canonical.is_file().then_some(canonical)
}

fn is_public_file(relative: &str) -> bool {
    relative == MANIFEST_NAME
        || relative == ".well-known/mossbridge.json"
        || relative.starts_with("files/")
}

fn resolve_pack_file(state: &ServeState, configured: &Path) -> Option<PathBuf> {
    let root = state.pack_root.as_deref()?;
    let metadata = fs::symlink_metadata(configured).ok()?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return None;
    }
    let canonical = fs::canonicalize(configured).ok()?;
    (canonical.starts_with(root) && canonical.is_file()).then_some(canonical)
}

fn is_unsafe_relative(relative: &str) -> bool {
    relative.split('/').any(|segment| {
        segment.is_empty()
            || matches!(segment, "." | "..")
            || segment.contains('\\')
            || segment.chars().any(char::is_control)
    })
}

fn send_file(
    stream: &mut TcpStream,
    path: &Path,
    content_type: &str,
    cache_control: &str,
    include_body: bool,
) -> Result<()> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let length = file
        .metadata()
        .with_context(|| format!("inspect {}", path.display()))?
        .len();
    write_headers(stream, 200, "OK", content_type, length, cache_control)?;
    if include_body {
        std::io::copy(&mut file, stream).context("stream response body")?;
    }
    Ok(())
}

fn send_error(
    stream: &mut TcpStream,
    status: u16,
    message: &str,
    include_body: bool,
) -> Result<()> {
    let body = format!("{{\"error\":{message:?}}}\n");
    send_response(
        stream,
        status,
        reason(status),
        "application/json; charset=utf-8",
        body.as_bytes(),
        "no-store",
        include_body,
    )
}

fn send_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    cache_control: &str,
    include_body: bool,
) -> Result<()> {
    write_headers(
        stream,
        status,
        reason,
        content_type,
        body.len() as u64,
        cache_control,
    )?;
    if include_body {
        stream.write_all(body).context("write response body")?;
    }
    Ok(())
}

fn write_headers(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    length: u64,
    cache_control: &str,
) -> Result<()> {
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Server: {SERVER_VERSION}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {length}\r\n\
         Cache-Control: {cache_control}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\
         \r\n"
    );
    stream
        .write_all(response.as_bytes())
        .context("write response headers")
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    }
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => "application/json; charset=utf-8",
        Some("jar") => "application/java-archive",
        Some("zip") => "application/zip",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("toml" | "txt" | "cfg" | "conf" | "properties") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = hex_digit(bytes[index + 1])?;
            let low = hex_digit(bytes[index + 2])?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{load_state, percent_decode, serve_listener};
    use serde_json::json;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    struct TemporaryDirectory(PathBuf);

    impl TemporaryDirectory {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "mossbridge-server-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn decodes_percent_encoded_paths() {
        assert_eq!(
            percent_decode("/mods/%E7%A4%BA%E4%BE%8B.jar").as_deref(),
            Some("/mods/示例.jar")
        );
        assert!(percent_decode("/mods/%ZZ.jar").is_none());
    }

    #[test]
    fn serves_manifest_and_content_with_cache_headers() {
        let temporary = TemporaryDirectory::new("http");
        let root = temporary.path();
        let digest = "a".repeat(64);
        let content = b"example";
        let content_path = root.join("files").join(&digest).join("mods/example.jar");
        fs::create_dir_all(content_path.parent().unwrap()).unwrap();
        fs::write(&content_path, content).unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&json!({
                "schemaVersion": 1,
                "name": "Test",
                "packVersion": "1.0.0",
                "revision": "b".repeat(64),
                "server": "play.example.com:25565",
                "fileCount": 1,
                "totalBytes": content.len(),
                "files": [{
                    "path": "mods/example.jar",
                    "sha256": digest,
                    "size": content.len(),
                    "url": format!("files/{digest}/mods/example.jar"),
                    "side": "client"
                }]
            }))
            .unwrap(),
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let state = load_state(root.to_path_buf(), None, None, None).unwrap();
        let handle = thread::spawn(move || serve_listener(listener, state, server_stop));

        let health = request(address, "/healthz");
        assert_eq!(health.status, 200);

        let manifest = request(address, "/manifest.json");
        assert_eq!(manifest.status, 200);
        assert_eq!(manifest.header("cache-control"), Some("no-cache"));

        let content_response = request(address, &format!("/files/{digest}/mods/example.jar"));
        assert_eq!(content_response.status, 200);
        assert_eq!(content_response.body, content);
        assert!(
            content_response
                .header("cache-control")
                .unwrap()
                .contains("immutable")
        );

        let missing = request(address, "/missing");
        assert_eq!(missing.status, 404);
        assert_eq!(missing.header("cache-control"), Some("no-store"));

        let root_response = request(address, "/");
        assert_eq!(root_response.status, 404);

        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn serves_authenticated_pack_catalog_and_downloads() {
        let temporary = TemporaryDirectory::new("packs");
        let root = temporary.path().join("public");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&json!({
                "schemaVersion": 1,
                "name": "Test",
                "packVersion": "1.0.0",
                "revision": "b".repeat(64),
                "server": "play.example.com:25565",
                "files": []
            }))
            .unwrap(),
        )
        .unwrap();
        let packs = temporary.path().join("packs");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Rhyme.mrpack"), b"pack contents").unwrap();
        fs::write(packs.join("ignore.zip"), b"not a pack").unwrap();
        let anonymous_static_pack = root.join("packs/Rhyme.mrpack");
        fs::create_dir_all(anonymous_static_pack.parent().unwrap()).unwrap();
        fs::write(&anonymous_static_pack, b"must not be public").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let state = load_state(
            root.to_path_buf(),
            Some(&packs),
            Some("0123456789abcdef".to_string()),
            Some("play.example.com:25565".to_string()),
        )
        .unwrap();
        let handle = thread::spawn(move || serve_listener(listener, state, server_stop));

        let unauthorized = request(address, "/v1/packs");
        assert_eq!(unauthorized.status, 401);
        assert_eq!(unauthorized.header("www-authenticate"), Some("Bearer"));
        let static_bypass = request(address, "/packs/Rhyme.mrpack");
        assert_eq!(static_bypass.status, 404);

        let wrong_key = request_with_auth(address, "/v1/packs", "wrong-key-123456");
        assert_eq!(wrong_key.status, 401);

        let catalog_response = request_with_auth(address, "/v1/packs", "0123456789abcdef");
        assert_eq!(catalog_response.status, 200);
        let catalog: mossbridge_protocol::PackCatalog =
            serde_json::from_slice(&catalog_response.body).unwrap();
        assert_eq!(catalog.server.as_deref(), Some("play.example.com:25565"));
        assert_eq!(catalog.packs.len(), 1);
        let pack = &catalog.packs[0];
        assert_eq!(pack.name, "Rhyme");
        assert_eq!(pack.file_name, "Rhyme.mrpack");
        assert_eq!(pack.size, b"pack contents".len() as u64);
        assert_eq!(pack.sha256.len(), 64);

        let download_path = pack.download_url.clone();
        let download = request_with_auth(address, &download_path, "0123456789abcdef");
        assert_eq!(download.status, 200);
        assert_eq!(download.body, b"pack contents");
        assert_eq!(download.header("content-type"), Some("application/zip"));
        assert_eq!(download.header("cache-control"), Some("no-store"));

        let missing = request_with_auth(
            address,
            "/v1/packs/ffffffffffffffff/download",
            "0123456789abcdef",
        );
        assert_eq!(missing.status, 404);
        let unsafe_path =
            request_with_auth(address, "/v1/packs/%2e%2e/download", "0123456789abcdef");
        assert_eq!(unsafe_path.status, 404);

        let head =
            request_with_auth_and_method(address, "HEAD", &download_path, "0123456789abcdef");
        assert_eq!(head.status, 200);
        assert!(head.body.is_empty());

        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn serves_an_empty_pack_catalog_when_directory_is_not_configured() {
        let temporary = TemporaryDirectory::new("empty-packs");
        let root = temporary.path();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&json!({
                "schemaVersion": 1,
                "name": "Test",
                "packVersion": "1.0.0",
                "revision": "b".repeat(64),
                "files": []
            }))
            .unwrap(),
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let state = load_state(root.to_path_buf(), None, None, None).unwrap();
        let handle = thread::spawn(move || serve_listener(listener, state, server_stop));

        let response = request(address, "/v1/packs");
        assert_eq!(response.status, 200);
        let catalog: mossbridge_protocol::PackCatalog =
            serde_json::from_slice(&response.body).unwrap();
        assert!(catalog.packs.is_empty());

        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn rejects_a_pack_directory_inside_the_publish_root() {
        let temporary = TemporaryDirectory::new("packs-inside-root");
        let root = temporary.path();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&json!({
                "schemaVersion": 1,
                "name": "Test",
                "packVersion": "1.0.0",
                "revision": "b".repeat(64),
                "files": []
            }))
            .unwrap(),
        )
        .unwrap();
        let packs = root.join("packs");
        fs::create_dir_all(&packs).unwrap();
        fs::write(packs.join("Rhyme.mrpack"), b"pack contents").unwrap();

        let error = load_state(
            root.to_path_buf(),
            Some(&packs),
            Some("0123456789abcdef".to_string()),
            None,
        )
        .expect_err("reject authenticated packs inside the public root");

        assert!(format!("{error:#}").contains("outside the publish directory"));
    }

    struct Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Response {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(header, _)| header.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    fn request(address: SocketAddr, path: &str) -> Response {
        request_with_auth_and_method(address, "GET", path, "")
    }

    fn request_with_auth(address: SocketAddr, path: &str, token: &str) -> Response {
        request_with_auth_and_method(address, "GET", path, token)
    }

    fn request_with_auth_and_method(
        address: SocketAddr,
        method: &str,
        path: &str,
        token: &str,
    ) -> Response {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let authorization = if token.is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {token}\r\n")
        };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{authorization}\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        let header = String::from_utf8_lossy(&response[..split]);
        let mut lines = header.lines();
        let status = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.to_string(), value.trim().to_string()))
            .collect();
        Response {
            status,
            headers,
            body: response[split + 4..].to_vec(),
        }
    }
}
