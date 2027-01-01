//! Localhost GUI server for `smelt ui` and the TUI's live web toggle.
//! Runs purely locally on 127.0.0.1 with zero external network access.
//! Zero extra runtime dependencies (uses std::net + std::thread).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use smelt_core::{Confidence, Format, assess_fidelity, read_document, reader_for, writer_for};
use smelt_detect::detect;

use crate::SmeltError;
use crate::cli::UiArgs;

const HTML_CONTENT: &str = include_str!("ui_assets.html");

const ALL_FORMATS: [Format; 22] = [
    Format::Markdown,
    Format::Html,
    Format::Text,
    Format::Csv,
    Format::Tsv,
    Format::Json,
    Format::Docx,
    Format::Odt,
    Format::Xlsx,
    Format::Ods,
    Format::Pptx,
    Format::Odp,
    Format::Epub,
    Format::Pdf,
    Format::Rtf,
    Format::Latex,
    Format::Man,
    Format::Org,
    Format::Rst,
    Format::AsciiDoc,
    Format::Mobi,
    Format::Azw,
];

/// Background handle used by the TUI `web [w]` toggle to start/stop the
/// localhost web client cleanly without blocking the terminal loop.
pub struct BackgroundServer {
    port: u16,
    url: String,
    running: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl BackgroundServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn shutdown(&mut self) {
        if self.running.swap(false, Ordering::SeqCst) {
            // Wake the blocking `accept()` call on localhost immediately.
            let _ = TcpStream::connect(("127.0.0.1", self.port));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BackgroundServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Bind on `127.0.0.1:preferred_port` (falling back to an ephemeral port if busy)
/// and serve requests concurrently on a background thread.
pub fn spawn_background(preferred_port: u16) -> Result<BackgroundServer, SmeltError> {
    let listener = TcpListener::bind(("127.0.0.1", preferred_port))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .map_err(|e| SmeltError::new(1, format!("failed to bind local GUI server: {e}")))?;

    let port = listener
        .local_addr()
        .map_err(|e| SmeltError::new(1, format!("failed to read local GUI address: {e}")))?
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);

    let handle = thread::spawn(move || {
        for stream in listener.incoming() {
            if !flag.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(stream) = stream {
                thread::spawn(move || {
                    let _ = handle_client(stream);
                });
            }
        }
    });

    Ok(BackgroundServer {
        port,
        url,
        running,
        handle: Some(handle),
    })
}

pub fn run(args: &UiArgs) -> Result<(), SmeltError> {
    let host = "127.0.0.1";
    let listener = TcpListener::bind((host, args.port)).map_err(|e| {
        SmeltError::new(
            1,
            format!(
                "failed to bind local GUI server to {host}:{}: {e}",
                args.port
            ),
        )
    })?;

    let port = listener.local_addr().map(|a| a.port()).unwrap_or(args.port);
    let url = format!("http://{host}:{port}");
    println!("smelt ui: serving local GUI on {url} (Ctrl+C to quit)");

    if !args.no_open {
        open_browser(&url);
    }

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(move || {
                    if let Err(e) = handle_client(stream) {
                        eprintln!("smelt ui: connection error: {e}");
                    }
                });
            }
            Err(e) => {
                eprintln!("smelt ui: accept error: {e}");
            }
        }
    }

    Ok(())
}

/// Open `url` in the system's default browser without blocking.
pub fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();

    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();

    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}

/// Return canonical extensions for all formats compiled with both reader and writer.
pub fn supported_format_exts() -> Vec<&'static str> {
    ALL_FORMATS
        .iter()
        .copied()
        .filter(|&fmt| reader_for(fmt).is_some() && writer_for(fmt).is_some())
        .map(Format::ext)
        .collect()
}

fn handle_client(mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }

    let method = parts[0];
    let full_path = parts[1];

    let mut content_length = 0usize;
    let mut filename_hint: Option<String> = None;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            let lower = name.trim().to_ascii_lowercase();
            let val = val.trim();
            if lower == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if lower == "x-filename" && !val.is_empty() {
                filename_hint = Some(percent_decode(val));
            }
        }
        line.clear();
    }

    let (path, query) = match full_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (full_path, ""),
    };

    match (method, path) {
        ("GET", "/" | "/index.html") => {
            write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                HTML_CONTENT.as_bytes(),
                &[],
            )?;
        }
        ("GET", "/api/formats") => {
            let exts = supported_format_exts();
            let json = serde_json::to_string(&exts).unwrap_or_else(|_| "[]".to_string());
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                json.as_bytes(),
                &[],
            )?;
        }
        ("POST", "/api/detect") => {
            let body_bytes = read_body(&mut reader, content_length)?;
            let ext = filename_ext(filename_hint.as_deref());
            let d = detect(&body_bytes, ext.as_deref());
            let conf = match d.confidence {
                Confidence::Certain => "certain",
                Confidence::Guessed => "guessed",
            };
            let payload = serde_json::json!({
                "format": if d.format == Format::Unknown { "unknown" } else { d.format.ext() },
                "name": d.format.name(),
                "confidence": conf,
                "evidence": d.evidence,
            })
            .to_string();
            write_response(
                &mut stream,
                "200 OK",
                "application/json",
                payload.as_bytes(),
                &[],
            )?;
        }
        ("POST", "/api/convert") => {
            let body_bytes = read_body(&mut reader, content_length)?;
            let target_name = parse_query_param(query, "to").unwrap_or_else(|| "html".to_string());
            let source_name = parse_query_param(query, "from");

            let started = Instant::now();
            match perform_conversion(
                &body_bytes,
                source_name.as_deref(),
                &target_name,
                filename_hint.as_deref(),
            ) {
                Ok(res) => {
                    let ms = started.elapsed().as_millis();
                    let ms_str = ms.to_string();
                    let fid_str = res.fidelity_pct.to_string();
                    let headers = [
                        ("X-Source-Format", res.source_ext),
                        ("X-Elapsed-Ms", ms_str.as_str()),
                        ("X-Fidelity-Pct", fid_str.as_str()),
                    ];
                    write_response(&mut stream, "200 OK", res.mime, &res.bytes, &headers)?;
                }
                Err(err_msg) => {
                    write_response(
                        &mut stream,
                        "400 Bad Request",
                        "text/plain; charset=utf-8",
                        err_msg.as_bytes(),
                        &[],
                    )?;
                }
            }
        }
        _ => {
            write_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"404 Not Found",
                &[],
            )?;
        }
    }

    stream.flush()?;
    Ok(())
}

fn read_body<R: Read>(reader: &mut R, content_length: usize) -> std::io::Result<Vec<u8>> {
    // Bound upload size to 64 MiB on localhost to avoid runaway allocations.
    const MAX_BODY: usize = 64 * 1024 * 1024;
    let clamped = content_length.min(MAX_BODY);
    let mut body = vec![0u8; clamped];
    reader.read_exact(&mut body)?;
    Ok(body)
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    Ok(())
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn filename_ext(filename: Option<&str>) -> Option<String> {
    filename
        .and_then(|name| std::path::Path::new(name).extension())
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

struct ConversionOutput {
    bytes: Vec<u8>,
    mime: &'static str,
    source_ext: &'static str,
    fidelity_pct: u8,
}

fn perform_conversion(
    input_bytes: &[u8],
    from_name: Option<&str>,
    to_name: &str,
    filename_hint: Option<&str>,
) -> Result<ConversionOutput, String> {
    let target = Format::from_name(to_name)
        .ok_or_else(|| format!("unsupported target format: {to_name}"))?;

    let (source, detected_ext) = match from_name {
        Some(name) if !name.is_empty() && name != "auto" => {
            let f = Format::from_name(name)
                .ok_or_else(|| format!("unsupported source format: {name}"))?;
            (f, f.ext())
        }
        _ => {
            let ext = filename_ext(filename_hint);
            let d = detect(input_bytes, ext.as_deref());
            let reader_fmt = if d.format == Format::Text {
                Format::Markdown
            } else {
                d.format
            };
            (reader_fmt, d.format.ext())
        }
    };

    let doc = read_document(source, input_bytes)
        .map_err(|e| format!("cannot parse input as {}: {e}", source.name()))?;

    let writer = writer_for(target)
        .ok_or_else(|| format!("no writer available for target {}", target.name()))?;

    let out = writer
        .write(&doc, target)
        .map_err(|e| format!("failed to write {}: {e}", target.name()))?;

    let fidelity_pct = if reader_for(target).is_some() {
        read_document(target, &out)
            .map(|rt| assess_fidelity(&doc, &rt).score_pct)
            .unwrap_or(100)
    } else {
        100
    };

    let mime = match target {
        Format::Html => "text/html; charset=utf-8",
        Format::Markdown => "text/markdown; charset=utf-8",
        Format::Text => "text/plain; charset=utf-8",
        Format::Csv => "text/csv; charset=utf-8",
        Format::Tsv => "text/tab-separated-values; charset=utf-8",
        Format::Json => "application/json; charset=utf-8",
        Format::Latex => "application/x-latex; charset=utf-8",
        Format::Man => "text/troff; charset=utf-8",
        Format::Org | Format::Rst | Format::AsciiDoc => "text/plain; charset=utf-8",
        Format::Pdf => "application/pdf",
        Format::Epub => "application/epub+zip",
        Format::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Format::Odt => "application/vnd.oasis.opendocument.text",
        Format::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Format::Ods => "application/vnd.oasis.opendocument.spreadsheet",
        Format::Pptx => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Format::Odp => "application/vnd.oasis.opendocument.presentation",
        Format::Rtf => "application/rtf",
        _ => "application/octet-stream",
    };

    Ok(ConversionOutput {
        bytes: out,
        mime,
        source_ext: detected_ext,
        fidelity_pct,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_server_starts_serves_and_stops() {
        let mut srv = spawn_background(0).expect("spawn background server");
        assert!(srv.port() > 0);
        assert!(srv.url().starts_with("http://127.0.0.1:"));

        let mut stream = TcpStream::connect(("127.0.0.1", srv.port())).expect("connect");
        stream
            .write_all(b"GET /api/formats HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .expect("write");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read");
        assert!(resp.contains("\"docx\""));
        assert!(resp.contains("\"odt\""));
        assert!(resp.contains("\"rtf\""));

        srv.shutdown();
    }
}
