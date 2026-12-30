use super::*;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{Seek, SeekFrom};
use std::net::{IpAddr, TcpStream};

pub(super) fn listen(
    listener: TcpListener,
    net: Network,
    state: Arc<State>,
    config: Arc<ServerConfig>,
) {
    while state.live() {
        match listener.accept() {
            Ok((socket, peer)) => {
                if !matches!(peer.ip(),IpAddr::V4(ip) if net.contains(ip))
                    || state.active.load(Ordering::Relaxed) >= 4
                {
                    continue;
                }
                state.active.fetch_add(1, Ordering::Relaxed);
                let current = state.clone();
                let config = config.clone();
                if std::thread::Builder::new()
                    .spawn(move || {
                        if let Err(_error) = handle(socket, config, &current) {
                            #[cfg(test)]
                            eprintln!("Test share connection closed: {_error}");
                        }
                        current.active.fetch_sub(1, Ordering::Relaxed);
                    })
                    .is_err()
                {
                    state.active.fetch_sub(1, Ordering::Relaxed);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60))
            }
            Err(_) => break,
        }
    }
    state.job.cancel();
}

fn handle(socket: TcpStream, config: Arc<ServerConfig>, state: &State) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(8)))?;
    socket.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut stream = StreamOwned::new(
        ServerConnection::new(config).map_err(io::Error::other)?,
        socket,
    );
    let mut data = [0; 16384];
    let mut n = 0;
    let start = Instant::now();
    while state.live() && n < data.len() && start.elapsed() < Duration::from_secs(12) {
        let read = stream.read(&mut data[n..])?;
        if read == 0 {
            break;
        }
        n += read;
        if data[..n].windows(4).any(|b| b == b"\r\n\r\n") {
            serve(&data[..n], &mut stream, state)?;
            stream.conn.send_close_notify();
            return stream.flush();
        }
    }
    Ok(())
}

fn empty(out: &mut impl Write, code: &str) -> io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {code}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Length: 0\r\n\r\n"
    )
}

fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    if a.is_empty() {
        let length = b.parse::<u64>().ok()?;
        return (length > 0).then_some((size.saturating_sub(length), size));
    }
    let start = a.parse::<u64>().ok()?;
    let last = if b.is_empty() {
        end
    } else {
        b.parse::<u64>().ok()?.min(end)
    };
    (start <= last).then_some((start, last + 1))
}

fn serve(data: &[u8], out: &mut (impl Write + Read), state: &State) -> io::Result<()> {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    let Ok(httparse::Status::Complete(start)) = req.parse(data) else {
        return empty(out, "400 Bad Request");
    };
    if !state.live() {
        return empty(out, "410 Gone");
    }
    let head = req.method == Some("HEAD");
    let path = req.path.unwrap_or_default();
    let header = |key: &str| {
        req.headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(key))
            .map(|h| h.value)
    };
    let root = format!("/{}/", state.token);
    if let Some(inbox) = &state.inbox {
        if path == root && req.method == Some("GET") {
            let page = include_str!("inbox.html");
            return write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\nConnection: close\r\n\r\n{page}",
                page.len()
            );
        }
        if req.method != Some("POST") || header("transfer-encoding").is_some() {
            return empty(out, "400 Bad Request");
        }
        if path == "/upload" || path == "/pair" {
            if let Some(error) = check_pin(state, header("x-filepika-code")) {
                return empty(out, error);
            }
            if path == "/pair" {
                return empty(out, "204 No Content");
            }
            if header("x-sha256").is_none_or(|v| v.is_empty()) {
                return empty(out, "400 Bad Request");
            }
        } else if path != format!("{root}upload") {
            return empty(out, "404 Not Found");
        }
        let field = |key: &str| {
            header(key)
                .and_then(|v| std::str::from_utf8(v).ok())
                .unwrap_or("")
        };
        let Ok(len) = field("content-length").parse::<usize>() else {
            return empty(out, "411 Length Required");
        };
        if len > connect::CHUNK {
            return empty(out, "413 Payload Too Large");
        }
        let mut body = vec![0; len];
        (&data[start..]).chain(&mut *out).read_exact(&mut body)?;
        if !state.live() {
            return empty(out, "410 Gone");
        }
        let status = inbox.append(field, &body);
        return empty(out, status);
    }
    if !matches!(req.method, Some("GET" | "HEAD")) {
        return empty(out, "400 Bad Request");
    }
    let file = state.file.as_ref().unwrap();
    if path == root {
        let safe = file
            .name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let page = include_str!("mobile.html")
            .replace("{size}", &crate::view::bytes(file.size))
            .replace("{name}", &safe);
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'\r\nConnection: close\r\n\r\n",
            page.len()
        )?;
        if !head {
            out.write_all(page.as_bytes())?;
        }
        return Ok(());
    }
    if path == "/receive" {
        if let Some(error) = check_pin(state, header("x-filepika-code")) {
            return empty(out, error);
        }
    } else if path != format!("{root}download") {
        return empty(out, "404 Not Found");
    }
    let size = file.size;
    let mut input = File::open(&file.path)?;
    let (start, end) = if let Some(value) = header("range") {
        let Some((start, end)) = std::str::from_utf8(value).ok().and_then(|s| range(s, size))
        else {
            return write!(
                out,
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        };
        input.seek(SeekFrom::Start(start))?;
        write!(
            out,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{size}\r\n",
            end - 1
        )?;
        (start, end)
    } else {
        write!(out, "HTTP/1.1 200 OK\r\n")?;
        (0, size)
    };
    let encoded = file
        .name
        .bytes()
        .map(|b| format!("%{b:02X}"))
        .collect::<String>();
    let fallback: String = file
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._- ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    write!(
        out,
        "Content-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nX-FilePika-Name: {}\r\nX-FilePika-SHA256: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        end - start,
        B64.encode(&file.name),
        file.hash
    )?;
    if head {
        return Ok(());
    }
    let mut buf = vec![0; 64 * 1024];
    let mut pos = start;
    while pos < end && state.live() {
        let n = (end - pos).min(buf.len() as u64) as usize;
        input.read_exact(&mut buf[..n])?;
        out.write_all(&buf[..n])?;
        pos += n as u64;
        state.job.bytes.store(pos, Ordering::Relaxed);
    }
    out.flush()?;
    if pos == size && state.live() {
        state.completed.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

fn check_pin(state: &State, pin: Option<&[u8]>) -> Option<&'static str> {
    if state.failures.load(Ordering::Relaxed) >= 5 {
        return Some("429 Too Many Requests");
    }
    if pin != Some(state.pin.as_bytes()) {
        if pin.is_some() {
            state.failures.fetch_add(1, Ordering::Relaxed);
        }
        return Some("403 Forbidden");
    }
    None
}
