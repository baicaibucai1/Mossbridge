use crate::args::ServeOptions;
use anyhow::{Context, Result};
use mossbridge_protocol::ServerManifest;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const MANIFEST_NAME: &str = "manifest.json";
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_TARGET_BYTES: usize = 4 * 1024;
const SERVER_VERSION: &str = "MossbridgeUpdate/0.2";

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
    println!(
        "serving {} {} on http://{address}",
        manifest.name, manifest.pack_version
    );
    println!("revision: {}", manifest.revision);
    println!("root: {}", root.display());

    let stop = Arc::new(AtomicBool::new(false));
    serve_listener(listener, root, stop)
}

fn serve_listener(listener: TcpListener, root: PathBuf, stop: Arc<AtomicBool>) -> Result<()> {
    let root = fs::canonicalize(&root)
        .with_context(|| format!("resolve publish directory {}", root.display()))?;
    listener
        .set_nonblocking(true)
        .context("configure publish listener")?;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let root = root.clone();
                thread::spawn(move || {
                    if let Err(error) = handle_connection(stream, &root) {
                        eprintln!("request error: {error:#}");
                    }
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error).context("accept publish request"),
        }
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> Result<()> {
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

    let Some(relative) = path.strip_prefix('/') else {
        send_error(&mut stream, 400, "invalid request path", include_body)?;
        return Ok(());
    };
    if relative.is_empty() || is_unsafe_relative(relative) {
        send_error(&mut stream, 404, "not found", include_body)?;
        return Ok(());
    }
    let Some(file_path) = resolve_file(root, relative) else {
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

fn resolve_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let candidate = root.join(Path::new(relative));
    let canonical = fs::canonicalize(candidate).ok()?;
    if !canonical.starts_with(root) {
        return None;
    }
    canonical.is_file().then_some(canonical)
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
    use super::{percent_decode, serve_listener};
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
        let server_root = root.to_path_buf();
        let handle = thread::spawn(move || serve_listener(listener, server_root, server_stop));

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
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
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
