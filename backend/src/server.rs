use crate::data::IpData;
use crate::journal::{
    events_payload, now_ms, snapshot_with_stats, window_ms, Event, EventsPayload, Hub, WindowStats,
    LOG_LIMIT, LOG_LIMITS,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const BATCH_LIMIT: usize = 100;
const MAX_BATCH_BYTES: usize = 8192;
const MAX_CONNECTIONS: usize = 32;
const SEEN_LIMIT: usize = 8192;
const SSE_TICK_INTERVAL: Duration = Duration::from_secs(10);
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
static ACTIVE_CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

struct Request {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct App {
    data: Arc<IpData>,
    hub: Arc<Hub>,
    hosts: HashSet<String>,
    site: Option<[f64; 2]>,
    frontend: PathBuf,
}

pub fn run_service(args: &[String]) -> Result<(), String> {
    let mut port: u16 = 8765;
    let mut host: Option<String> = None;
    let mut site: Option<[f64; 2]> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--port" => {
                let value = args.get(index + 1).ok_or_else(|| "--port 需要端口号".to_string())?;
                port = value.parse().map_err(|_| format!("无效端口：{value}"))?;
                index += 2;
            }
            "--host" => {
                let value = args.get(index + 1).ok_or_else(|| "--host 需要域名".to_string())?;
                host = Some(value.to_ascii_lowercase());
                index += 2;
            }
            "--site" => {
                let lon = args.get(index + 1).ok_or_else(|| "--site 需要经度和纬度".to_string())?;
                let lat = args.get(index + 2).ok_or_else(|| "--site 需要经度和纬度".to_string())?;
                let lon: f64 = lon.parse().map_err(|_| format!("无效经度：{lon}"))?;
                let lat: f64 = lat.parse().map_err(|_| format!("无效纬度：{lat}"))?;
                if !lon.is_finite() || !lat.is_finite() || !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) {
                    return Err("站点坐标超出范围".to_string());
                }
                site = Some([lon, lat]);
                index += 3;
            }
            "-h" | "--help" => {
                println!("用法：ipdetail serve [--port 8765] [--host 域名] [--site 经度 纬度]");
                return Ok(());
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    if port == 0 {
        return Err("端口不能为 0".to_string());
    }
    let frontend = find_frontend()?;
    let frontend = fs::canonicalize(&frontend).unwrap_or(frontend);
    let data = Arc::new(IpData::open()?);
    let hub = Arc::new(Hub::new(Arc::clone(&data)));
    let mut hosts = HashSet::new();
    hosts.insert("127.0.0.1".to_string());
    hosts.insert("localhost".to_string());
    if let Some(host) = host {
        hosts.insert(host);
    }
    let app = Arc::new(App { data, hub, hosts, site, frontend });
    let listener = bind_loopback(port).map_err(|error| format!("bind 127.0.0.1:{port}: {error}"))?;
    eprintln!("ipdetail serving on 127.0.0.1:{port}");
    for stream in listener.incoming() {
        match stream {
            Ok(mut stream) => {
                if ACTIVE_CONNECTIONS.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                    ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
                    let _ = json_error(&mut stream, 503, "服务繁忙");
                    continue;
                }
                let app = Arc::clone(&app);
                let spawned = thread::Builder::new().name("ipdetail-conn".to_string()).spawn(move || {
                    let _ = stream.set_nodelay(true);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                    handle_connection(&mut stream, &app);
                    ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
                });
                if let Err(error) = spawned {
                    ACTIVE_CONNECTIONS.fetch_sub(1, Ordering::Relaxed);
                    eprintln!("spawn connection thread: {error}");
                }
            }
            Err(error) => eprintln!("accept error: {error}"),
        }
    }
    Ok(())
}

fn find_frontend() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(value) = env::var("IPDETAIL_FRONTEND") {
        candidates.push(PathBuf::from(value));
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            candidates.push(parent.join("frontend"));
            candidates.push(parent.join("../frontend"));
        }
    }
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.join("frontend"));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.join("frontend"));
        }
    }
    for candidate in candidates {
        if candidate.join("index.html").is_file() {
            return Ok(candidate);
        }
    }
    Err("找不到 frontend/index.html（可设置 IPDETAIL_FRONTEND）".to_string())
}

fn bind_loopback(port: u16) -> io::Result<TcpListener> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let one: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &one as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        let mut address: libc::sockaddr_in = std::mem::zeroed();
        address.sin_family = libc::AF_INET as libc::sa_family_t;
        address.sin_port = port.to_be();
        address.sin_addr = libc::in_addr { s_addr: u32::from_ne_bytes([127, 0, 0, 1]) };
        if libc::bind(
            fd,
            &address as *const libc::sockaddr_in as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) < 0
        {
            let error = io::Error::last_os_error();
            libc::close(fd);
            return Err(error);
        }
        if libc::listen(fd, 32) < 0 {
            let error = io::Error::last_os_error();
            libc::close(fd);
            return Err(error);
        }
        Ok(TcpListener::from_raw_fd(fd))
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        if let Some(position) = find_header_end(&buffer) {
            break position;
        }
        if buffer.len() > 65_536 {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]);
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let mut body = Vec::new();
    if method == "POST" {
        if let Some(length) = headers.get("content-length").and_then(|value| value.parse::<usize>().ok()) {
            if length <= MAX_BATCH_BYTES {
                let start = header_end + 4;
                if start < buffer.len() {
                    body.extend_from_slice(&buffer[start..]);
                }
                while body.len() < length {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => body.extend_from_slice(&chunk[..count]),
                    }
                }
                body.truncate(length);
            }
        }
    }
    Some(Request { method, target, headers, body })
}

fn handle_connection(stream: &mut TcpStream, app: &App) {
    let Some(request) = read_request(stream) else {
        return;
    };
    let peer_ip = stream.peer_addr().map(|address| address.ip()).unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    match request.method.as_str() {
        "GET" => handle_get(stream, &request, app, peer_ip),
        "POST" => handle_post(stream, &request, app),
        _ => {
            let _ = json_error(stream, 501, "不支持的请求方法");
        }
    }
}

fn allowed_host(headers: &HashMap<String, String>, hosts: &HashSet<String>) -> bool {
    let Some(host) = headers.get("host") else {
        return false;
    };
    let name = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    hosts.contains(&name)
}

fn visitor_ip(headers: &HashMap<String, String>, peer: IpAddr) -> String {
    if let Some(value) = headers.get("x-real-ip") {
        return value.trim().parse::<IpAddr>().map(|ip| ip.to_string()).unwrap_or_default();
    }
    peer.to_string()
}

fn origin_allowed(headers: &HashMap<String, String>) -> bool {
    let Some(origin) = headers.get("origin") else {
        return true;
    };
    let host = headers.get("host").map(String::as_str).unwrap_or("");
    origin == &format!("http://{host}") || origin == &format!("https://{host}")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => output.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                if let (Some(high), Some(low)) = (high, low) {
                    output.push((high * 16 + low) as u8);
                    index += 2;
                } else {
                    output.push(b'%');
                }
            }
            byte => output.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn parse_log_limit(query: &str) -> Result<usize, ()> {
    let Some(raw) = query_get(query, "limit") else {
        return Ok(LOG_LIMIT);
    };
    match raw.parse::<usize>() {
        Ok(limit) if LOG_LIMITS.contains(&limit) => Ok(limit),
        _ => Err(()),
    }
}

fn query_get(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(raw_key) != name {
            continue;
        }
        let value = percent_decode(raw_value);
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

fn content_type_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "geojson" => "application/geo+json",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn static_relative(path: &str) -> Option<&str> {
    if path == "/" || path == "/fwlog" {
        return Some("index.html");
    }
    let relative = path.strip_prefix('/')?;
    if relative.is_empty() || relative.contains('\\') || relative.contains('\0') {
        return None;
    }
    if relative.split('/').any(|segment| segment.is_empty() || segment == "." || segment == "..") {
        return None;
    }
    Some(relative)
}

fn handle_get(stream: &mut TcpStream, request: &Request, app: &App, peer_ip: IpAddr) {
    if !allowed_host(&request.headers, &app.hosts) {
        let _ = json_error(stream, 403, "未授权的看板域名");
        return;
    }
    let (path, query) = request.target.split_once('?').unwrap_or((request.target.as_str(), ""));
    if path == "/api/visitor" {
        let ip = visitor_ip(&request.headers, peer_ip);
        let _ = json_response(stream, 200, &json!({ "ip": ip }));
        return;
    }
    if path == "/api/events/stream" {
        let window = query_get(query, "window").unwrap_or_else(|| "15m".to_string());
        if window_ms(&window).is_none() {
            let _ = json_error(stream, 400, "无效的时间范围");
            return;
        }
        let limit = match parse_log_limit(query) {
            Ok(limit) => limit,
            Err(()) => {
                let _ = json_error(stream, 400, "无效的显示条数");
                return;
            }
        };
        handle_events_stream(stream, app, &window, limit);
        return;
    }
    if path == "/api/events" {
        let window = query_get(query, "window").unwrap_or_else(|| "15m".to_string());
        if window_ms(&window).is_none() {
            let _ = json_error(stream, 400, "无效的时间范围");
            return;
        }
        let limit = match parse_log_limit(query) {
            Ok(limit) => limit,
            Err(()) => {
                let _ = json_error(stream, 400, "无效的显示条数");
                return;
            }
        };
        let cursor = query_get(query, "cursor");
        match events_payload(&window, cursor.as_deref(), limit, app.site, &app.data) {
            Ok(payload) => match serde_json::to_value(&payload) {
                Ok(value) => {
                    let _ = json_response(stream, 200, &value);
                }
                Err(error) => {
                    eprintln!("序列化事件失败：{error}");
                    let _ = json_error(stream, 500, "事件序列化失败");
                }
            },
            Err(error) => {
                eprintln!("读取防火墙事件失败：{error}");
                let _ = json_error(stream, 503, "暂时无法读取防火墙日志或归属地数据库");
            }
        }
        return;
    }
    if path.starts_with("/api/") {
        let _ = json_error(stream, 404, "页面不存在");
        return;
    }
    if let Some(relative) = static_relative(path) {
        let Ok(resolved) = fs::canonicalize(app.frontend.join(relative)) else {
            let _ = json_error(stream, 404, "页面不存在");
            return;
        };
        if !resolved.starts_with(&app.frontend) || !resolved.is_file() {
            let _ = json_error(stream, 404, "页面不存在");
            return;
        }
        match fs::read(&resolved) {
            Ok(body) => {
                let cache_control = if relative.starts_with("assets/") {
                    "public, max-age=31536000, immutable"
                } else if relative == "land.geojson" {
                    "public, max-age=86400"
                } else {
                    "no-store"
                };
                let _ = write_response_with_cache(
                    stream,
                    200,
                    content_type_for(relative),
                    &body,
                    cache_control,
                );
            }
            Err(error) => {
                eprintln!("读取前端资源 {relative} 失败：{error}");
                let _ = json_error(stream, 500, "前端资源读取失败");
            }
        }
        return;
    }
    let _ = json_error(stream, 404, "页面不存在");
}

struct SeenIds {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl SeenIds {
    fn new(events: &[Event]) -> Self {
        let mut seen = Self { set: HashSet::new(), order: VecDeque::new() };
        for event in events {
            seen.remember(event.id.clone());
        }
        seen
    }

    fn remember(&mut self, id: String) -> bool {
        if !self.set.insert(id.clone()) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > SEEN_LIMIT {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        true
    }
}

fn client_closed(stream: &TcpStream) -> bool {
    let fd = stream.as_raw_fd();
    let mut byte = 0u8;
    let result = unsafe {
        libc::recv(
            fd,
            &mut byte as *mut u8 as *mut libc::c_void,
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if result == 0 {
        return true;
    }
    if result < 0 {
        let error = io::Error::last_os_error();
        let Some(code) = error.raw_os_error() else { return true };
        return code != libc::EAGAIN && code != libc::EWOULDBLOCK && code != libc::EINTR;
    }
    false
}

fn write_sse_headers(stream: &mut TcpStream) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {CSP}\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    stream.flush()
}

fn write_sse_event(
    stream: &mut TcpStream,
    event_name: &str,
    value: &Value,
    id: Option<&str>,
) -> io::Result<()> {
    let data = serde_json::to_vec(value)
        .map_err(|error| io::Error::new(io::ErrorKind::Other, error))?;
    let mut body = Vec::with_capacity(data.len() + 80);
    body.extend_from_slice(b"event: ");
    body.extend_from_slice(event_name.as_bytes());
    body.push(b'\n');
    if let Some(id) = id.filter(|value| !value.is_empty()) {
        body.extend_from_slice(b"id: ");
        body.extend_from_slice(id.as_bytes());
        body.push(b'\n');
    }
    body.extend_from_slice(b"data: ");
    body.extend_from_slice(&data);
    body.extend_from_slice(b"\n\n");
    write!(stream, "{:x}\r\n", body.len())?;
    stream.write_all(&body)?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn send_update(
    stream: &mut TcpStream,
    site: Option<[f64; 2]>,
    events: Vec<Event>,
    cutoff: u64,
    updated: u64,
    stats: WindowStats,
    limit: usize,
) -> io::Result<()> {
    let cursor = events.last().map(|event| event.id.clone());
    let payload = EventsPayload {
        events,
        cursor: cursor.clone(),
        reset: false,
        counts: None,
        stats: Some(stats),
        site,
        limit,
        cutoff,
        updated,
    };
    let value = serde_json::to_value(&payload)
        .map_err(|error| io::Error::new(io::ErrorKind::Other, error))?;
    write_sse_event(stream, "update", &value, cursor.as_deref())
}

fn collect_available(
    receiver: &std::sync::mpsc::Receiver<Event>,
    seen: &mut SeenIds,
    cutoff: u64,
) -> Vec<Event> {
    let mut batch = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        if event.time >= cutoff && seen.remember(event.id.clone()) {
            batch.push(event);
        }
    }
    batch
}

fn trim_batch(mut batch: Vec<Event>, limit: usize) -> Vec<Event> {
    if batch.len() > limit {
        let excess = batch.len() - limit;
        batch.drain(..excess);
    }
    batch
}

fn handle_events_stream(stream: &mut TcpStream, app: &App, window: &str, limit: usize) {
    let Some(span) = window_ms(window) else {
        let _ = json_error(stream, 400, "无效的时间范围");
        return;
    };
    // Register before taking the snapshot so events arriving during the snapshot are queued.
    let subscription = app.hub.subscribe();
    let (snapshot, mut stats_state) = match snapshot_with_stats(window, limit, app.site, app.data.as_ref()) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("读取防火墙事件失败：{error}");
            let _ = json_error(stream, 503, "暂时无法读取防火墙日志或归属地数据库");
            return;
        }
    };
    if write_sse_headers(stream).is_err() {
        return;
    }
    let snapshot_value = match serde_json::to_value(&snapshot) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("序列化事件失败：{error}");
            return;
        }
    };
    if write_sse_event(stream, "snapshot", &snapshot_value, snapshot.cursor.as_deref()).is_err() {
        return;
    }
    let mut seen = SeenIds::new(&snapshot.events);
    let mut last_tick = Instant::now();
    let now = now_ms();
    let cutoff = now.saturating_sub(span);
    let queued = collect_available(&subscription.receiver, &mut seen, cutoff);
    if !queued.is_empty() {
        stats_state.observe_batch(&queued, cutoff);
        let queued = trim_batch(queued, limit);
        if send_update(stream, app.site, queued, cutoff, now, stats_state.window_stats(), limit).is_err() {
            return;
        }
    }
    loop {
        if client_closed(stream) {
            break;
        }
        match subscription.receiver.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => {
                let updated = now_ms();
                let cutoff = updated.saturating_sub(span);
                let mut batch = Vec::new();
                if event.time >= cutoff && seen.remember(event.id.clone()) {
                    batch.push(event);
                }
                batch.extend(collect_available(&subscription.receiver, &mut seen, cutoff));
                if !batch.is_empty() {
                    stats_state.observe_batch(&batch, cutoff);
                    let batch = trim_batch(batch, limit);
                    if send_update(
                        stream,
                        app.site,
                        batch,
                        cutoff,
                        updated,
                        stats_state.window_stats(),
                        limit,
                    )
                    .is_err()
                    {
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if last_tick.elapsed() >= SSE_TICK_INTERVAL {
            if client_closed(stream) {
                break;
            }
            let updated = now_ms();
            let cutoff = updated.saturating_sub(span);
            stats_state.prune(cutoff);
            let tick = json!({
                "cutoff": cutoff,
                "updated": updated,
                "stats": stats_state.window_stats(),
            });
            if write_sse_event(stream, "tick", &tick, None).is_err() {
                break;
            }
            last_tick = Instant::now();
        }
    }
}

fn handle_post(stream: &mut TcpStream, request: &Request, app: &App) {
    if !allowed_host(&request.headers, &app.hosts) || !origin_allowed(&request.headers) {
        let _ = json_error(stream, 403, "请求来源无效");
        return;
    }
    if request.target != "/api/lookup" {
        let _ = json_error(stream, 404, "页面不存在");
        return;
    }
    let content_type = request
        .headers
        .get("content-type")
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type != "application/json" {
        let _ = json_error(stream, 415, "需要 JSON 请求");
        return;
    }
    let length_value = request.headers.get("content-length").map(String::as_str).unwrap_or("");
    if length_value.is_empty()
        || length_value.len() > 5
        || !length_value.bytes().all(|byte| byte.is_ascii_digit())
    {
        let _ = json_error(stream, 413, "请求过大");
        return;
    }
    let length: usize = match length_value.parse() {
        Ok(length) if length <= MAX_BATCH_BYTES => length,
        _ => {
            let _ = json_error(stream, 413, "请求过大");
            return;
        }
    };
    if request.body.len() < length {
        let _ = json_error(stream, 400, "无效的 JSON 请求");
        return;
    }
    let value: Value = match serde_json::from_slice(&request.body[..length]) {
        Ok(value) => value,
        Err(_) => {
            let _ = json_error(stream, 400, "无效的 JSON 请求");
            return;
        }
    };
    let values = value.get("ips").and_then(Value::as_array);
    let Some(values) = values.filter(|items| !items.is_empty() && items.len() <= BATCH_LIMIT) else {
        let _ = json_error(stream, 400, "每批请输入 1 至 100 个 IP");
        return;
    };
    let mut results = Vec::with_capacity(values.len());
    for item in values {
        if let Some(text) = item.as_str() {
            let trimmed = text.trim();
            if trimmed.contains('%') {
                results.push(json!({ "ip": text, "error": "无效的 IPv4 或 IPv6 地址" }));
                continue;
            }
            match trimmed.parse::<IpAddr>() {
                Ok(ip) => match serde_json::to_value(app.data.detail(ip)) {
                    Ok(detail) => results.push(detail),
                    Err(error) => {
                        eprintln!("序列化查询结果失败：{error}");
                        let _ = json_error(stream, 500, "查询结果序列化失败");
                        return;
                    }
                },
                Err(_) => results.push(json!({ "ip": text, "error": "无效的 IPv4 或 IPv6 地址" })),
            }
        } else {
            results.push(json!({ "ip": item.to_string(), "error": "无效的 IPv4 或 IPv6 地址" }));
        }
    }
    let _ = json_response(stream, 200, &json!({ "results": results }));
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

fn write_response_with_cache(
    stream: &mut TcpStream,
    status: u16,
    media: &str,
    body: &[u8],
    cache_control: &str,
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {media}\r\nContent-Length: {}\r\nCache-Control: {cache_control}\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {CSP}\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_response(stream: &mut TcpStream, status: u16, media: &str, body: &[u8]) -> io::Result<()> {
    write_response_with_cache(stream, status, media, body, "no-store")
}

fn json_response(stream: &mut TcpStream, status: u16, value: &Value) -> io::Result<()> {
    match serde_json::to_vec(value) {
        Ok(body) => write_response(stream, status, "application/json", &body),
        Err(error) => {
            eprintln!("序列化 JSON 响应失败：{error}");
            write_response(stream, 500, "application/json", b"{\"error\":\"internal error\"}")
        }
    }
}

fn json_error(stream: &mut TcpStream, status: u16, message: &str) -> io::Result<()> {
    json_response(stream, status, &json!({ "error": message }))
}
