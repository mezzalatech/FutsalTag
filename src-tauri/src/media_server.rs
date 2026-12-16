use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static MEDIA_SERVER_PORT: OnceLock<u16> = OnceLock::new();
static MEDIA_REGISTRY: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<String, PathBuf>> {
    MEDIA_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        _ => "application/octet-stream",
    }
}

pub fn parse_byte_range(range_header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let trimmed = range_header.trim();
    let prefix = "bytes=";
    if trimmed.len() < prefix.len() || !trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    let spec = trimmed[prefix.len()..].split(',').next()?.trim();
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((total_len.saturating_sub(suffix), total_len - 1));
    }

    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    if end_s.is_empty() {
        return Some((start, total_len - 1));
    }
    let end: u64 = end_s.parse().ok()?;
    if end < start {
        return None;
    }
    Some((start, end.min(total_len - 1)))
}

fn send_simple_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &str,
    body: &[u8],
) {
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Accept-Ranges: bytes\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
         Access-Control-Allow-Headers: Range\r\n\
         Access-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\n\
         Cache-Control: no-store\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {len}\r\n\
         {extra_headers}\
         Connection: close\r\n\r\n",
        status = status,
        content_type = content_type,
        len = body.len(),
        extra_headers = extra_headers
    );
    let _ = stream.write_all(header.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= 8192 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if buf.is_empty() {
        return;
    }

    let req = String::from_utf8_lossy(&buf);
    let mut lines = req.lines();
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    if method == "OPTIONS" {
        send_simple_response(&mut stream, "204 No Content", "text/plain; charset=utf-8", "", b"");
        return;
    }
    if method != "GET" && method != "HEAD" {
        send_simple_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            "",
            b"Method Not Allowed",
        );
        return;
    }

    let path_only = target.split('?').next().unwrap_or("");
    let Some(rest) = path_only.strip_prefix("/media/") else {
        send_simple_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"Not Found");
        return;
    };
    let token = rest.split('.').next().unwrap_or("");
    if token.is_empty() {
        send_simple_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"Not Found");
        return;
    }

    let file_path = registry().lock().ok().and_then(|map| map.get(token).cloned());
    let Some(file_path) = file_path else {
        send_simple_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"Not Found");
        return;
    };

    let Ok(mut file) = File::open(&file_path) else {
        send_simple_response(&mut stream, "404 Not Found", "text/plain; charset=utf-8", "", b"Not Found");
        return;
    };
    let Ok(meta) = file.metadata() else {
        send_simple_response(&mut stream, "500 Internal Server Error", "text/plain; charset=utf-8", "", b"Stat Error");
        return;
    };
    let total_len = meta.len();
    let content_type = mime_for_path(&file_path);

    let range_val = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("range") {
            Some(v.trim())
        } else {
            None
        }
    });

    let (status, start, end, extra_headers) = if let Some(rh) = range_val {
        let Some((s, e)) = parse_byte_range(rh, total_len) else {
            let extra = format!("Content-Range: bytes */{}\r\n", total_len);
            send_simple_response(
                &mut stream,
                "416 Range Not Satisfiable",
                "text/plain; charset=utf-8",
                &extra,
                b"Range Not Satisfiable",
            );
            return;
        };
        (
            "206 Partial Content",
            s,
            e,
            format!("Content-Range: bytes {}-{}/{}\r\n", s, e, total_len),
        )
    } else if total_len == 0 {
        send_simple_response(&mut stream, "200 OK", content_type, "", b"");
        return;
    } else {
        ("200 OK", 0, total_len - 1, String::new())
    };

    let send_len = end - start + 1;
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Accept-Ranges: bytes\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
         Access-Control-Allow-Headers: Range\r\n\
         Access-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\n\
         Cache-Control: no-store\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {send_len}\r\n\
         {extra_headers}\
         Connection: close\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    if method == "HEAD" {
        let _ = stream.flush();
        return;
    }

    if file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut remaining = send_len;
    let mut io_buf = vec![0u8; 65536];
    while remaining > 0 {
        let to_read = (remaining as usize).min(io_buf.len());
        match file.read(&mut io_buf[..to_read]) {
            Ok(0) => break,
            Ok(n) => {
                if stream.write_all(&io_buf[..n]).is_err() {
                    break;
                }
                remaining -= n as u64;
            }
            Err(_) => break,
        }
    }
    let _ = stream.flush();
}

fn ensure_server_started() -> Result<u16, String> {
    if let Some(&port) = MEDIA_SERVER_PORT.get() {
        return Ok(port);
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Gagal memulai localhost media server: {}", e))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Gagal membaca port media server: {}", e))?
        .port();

    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            if let Ok(stream) = incoming {
                std::thread::spawn(move || handle_client(stream));
            }
        }
    });

    Ok(*MEDIA_SERVER_PORT.get_or_init(|| port))
}

pub fn register_media_file(path: &Path) -> Result<String, String> {
    let port = ensure_server_started()?;
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut hasher = DefaultHasher::new();
    resolved.to_string_lossy().hash(&mut hasher);
    let token = format!("{:016x}", hasher.finish());

    let ext = resolved
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "mp4".to_string());

    if let Ok(mut map) = registry().lock() {
        map.insert(token.clone(), resolved);
    }

    Ok(format!("http://127.0.0.1:{}/media/{}.{}", port, token, ext))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_parse_byte_range_variants() {
        assert_eq!(parse_byte_range("bytes=0-1", 100), Some((0, 1)));
        assert_eq!(parse_byte_range("bytes=10-", 100), Some((10, 99)));
        assert_eq!(parse_byte_range("bytes=-5", 100), Some((95, 99)));
        assert_eq!(parse_byte_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_byte_range("bytes=100-110", 100), None);
        assert_eq!(parse_byte_range("bytes=20-10", 100), None);
        assert_eq!(parse_byte_range("bytes=-0", 100), None);
    }

    #[test]
    fn test_register_and_stream_range_206_and_head() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("futsaltag_media_srv_{}.mp4", now));
        let payload: Vec<u8> = (0..64u8).collect();
        fs::write(&tmp, &payload).unwrap();

        let url = register_media_file(&tmp).unwrap();
        let after_scheme = url.strip_prefix("http://").unwrap();
        let (addr, req_path) = after_scheme.split_once('/').unwrap();
        let req_path = format!("/{}", req_path);

        // Test HEAD
        let mut head_stream = TcpStream::connect(addr).unwrap();
        write!(
            head_stream,
            "HEAD {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            req_path, addr
        )
        .unwrap();
        let mut head_resp = String::new();
        head_stream.read_to_string(&mut head_resp).unwrap();
        assert!(head_resp.starts_with("HTTP/1.1 200 OK"), "head resp: {}", head_resp);
        assert!(head_resp.contains("Accept-Ranges: bytes"));
        assert!(head_resp.contains("Content-Length: 64"));
        assert!(head_resp.contains("Access-Control-Allow-Origin: *"));

        // Test GET Range: bytes=0-15
        let mut range_stream = TcpStream::connect(addr).unwrap();
        write!(
            range_stream,
            "GET {} HTTP/1.1\r\nHost: {}\r\nRange: bytes=0-15\r\nConnection: close\r\n\r\n",
            req_path, addr
        )
        .unwrap();
        let mut range_buf = Vec::new();
        range_stream.read_to_end(&mut range_buf).unwrap();
        let split_pos = range_buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let hdr = String::from_utf8_lossy(&range_buf[..split_pos]);
        let body = &range_buf[split_pos + 4..];
        assert!(hdr.starts_with("HTTP/1.1 206 Partial Content"), "hdr: {}", hdr);
        assert!(hdr.contains("Content-Range: bytes 0-15/64"));
        assert!(hdr.contains("Content-Length: 16"));
        assert!(hdr.contains("Access-Control-Allow-Origin: *"));
        assert_eq!(body, &payload[0..16]);

        let _ = fs::remove_file(&tmp);
    }
}
