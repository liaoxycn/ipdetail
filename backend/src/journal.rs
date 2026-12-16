use crate::data::{is_public_ip, IpData};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const LOG_LIMITS: [usize; 3] = [100, 500, 2000];
pub const LOG_LIMIT: usize = LOG_LIMITS[0];
const TAGS: [&str; 4] = ["ALLOW", "NONCN4", "IPV6", "DEFAULT"];
const NFT_PATTERN: &str = "^NFT-(ALLOW|NONCN4|IPV6|DEFAULT) ";
const JOURNAL_FIELDS: &str = "--output-fields=__CURSOR,__REALTIME_TIMESTAMP,MESSAGE";

/// Common LAN discovery/broadcast protocols that should stay out of firewall logs.
pub fn is_lan_noise(proto: &str, spt: &str, dpt: &str) -> bool {
    if !proto.eq_ignore_ascii_case("UDP") {
        return false;
    }
    const PORTS: [&str; 10] = [
        "67", "68", "137", "138", "546", "547", "1900", "3702", "5353", "5355",
    ];
    PORTS.iter().any(|port| *port == spt || *port == dpt)
}

pub struct Hub {
    subscribers: Mutex<HashMap<u64, SyncSender<Event>>>,
    next_id: AtomicU64,
    data: Arc<IpData>,
    watcher_running: AtomicBool,
}

pub struct Subscription {
    pub receiver: Receiver<Event>,
    hub: Arc<Hub>,
    id: u64,
}

impl Hub {
    pub fn new(data: Arc<IpData>) -> Self {
        Self {
            subscribers: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            data,
            watcher_running: AtomicBool::new(false),
        }
    }

    pub fn subscribe(self: &Arc<Self>) -> Subscription {
        let (sender, receiver) = mpsc::sync_channel(256);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let first = {
            let mut subscribers =
                self.subscribers.lock().unwrap_or_else(|error| error.into_inner());
            subscribers.insert(id, sender);
            subscribers.len() == 1
        };
        if first {
            self.ensure_watcher();
        }
        Subscription { receiver, hub: Arc::clone(self), id }
    }

    fn unsubscribe(&self, id: u64) {
        self.subscribers
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id);
    }

    fn has_subscribers(&self) -> bool {
        !self
            .subscribers
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }

    fn broadcast(&self, event: Event) {
        let mut subscribers = self.subscribers.lock().unwrap_or_else(|error| error.into_inner());
        subscribers.retain(|_, sender| match sender.try_send(event.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        });
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.hub.unsubscribe(self.id);
    }
}

impl Hub {
    fn ensure_watcher(self: &Arc<Self>) {
        if self
            .watcher_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let hub = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("journal-watch".to_string())
            .spawn(move || {
                loop {
                    if !hub.has_subscribers() {
                        break;
                    }
                    hub.follow_once();
                    if !hub.has_subscribers() {
                        break;
                    }
                    thread::sleep(Duration::from_secs(2));
                }
                hub.watcher_running.store(false, Ordering::SeqCst);
                if hub.has_subscribers() {
                    hub.ensure_watcher();
                }
            });
        if let Err(error) = spawned {
            self.watcher_running.store(false, Ordering::SeqCst);
            eprintln!("无法启动 journal watcher：{error}");
        }
    }

    fn follow_once(&self) {
        let child = Command::new("/usr/bin/journalctl")
            .args([
                "-k",
                "--follow",
                "--no-pager",
                "-o",
                "json",
                "-g",
                NFT_PATTERN,
                "--output-fields=__CURSOR,__REALTIME_TIMESTAMP,MESSAGE",
                "--lines=0",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut child) => {
                if let Some(mut stdout) = child.stdout.take() {
                    let fd = stdout.as_raw_fd();
                    let mut pending: Vec<u8> = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        if !self.has_subscribers() {
                            break;
                        }
                        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                        let ready = unsafe { libc::poll(&mut pfd, 1, 1000) };
                        if ready < 0 {
                            let error = std::io::Error::last_os_error();
                            if error.raw_os_error() == Some(libc::EINTR) {
                                continue;
                            }
                            break;
                        }
                        if ready == 0 {
                            continue;
                        }
                        if pfd.revents & libc::POLLIN != 0 {
                            match stdout.read(&mut chunk) {
                                Ok(0) => break,
                                Ok(count) => {
                                    pending.extend_from_slice(&chunk[..count]);
                                    while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                                        let raw: Vec<u8> = pending.drain(..=end).collect();
                                        let line = String::from_utf8_lossy(&raw[..raw.len().saturating_sub(1)]);
                                        let line = line.trim_end_matches('\r').trim();
                                        if !line.starts_with('{') {
                                            continue;
                                        }
                                        if let Ok(entry) = serde_json::from_str::<Value>(line) {
                                            if let Some(event) =
                                                parse_event(&entry, self.data.as_ref())
                                            {
                                                self.broadcast(event);
                                            }
                                        }
                                    }
                                    if pending.len() > 1_048_576 {
                                        pending.clear();
                                    }
                                }
                                Err(error)
                                    if error.kind() == std::io::ErrorKind::Interrupted
                                        || error.kind() == std::io::ErrorKind::WouldBlock =>
                                {
                                    continue
                                }
                                Err(_) => break,
                            }
                        }
                        if pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
                            && pfd.revents & libc::POLLIN == 0
                        {
                            break;
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(error) => eprintln!("journal watcher: {error}"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub id: String,
    pub time: u64,
    pub tag: String,
    pub ip: String,
    pub region: String,
    pub kind: String,
    pub asn: String,
    pub organization: String,
    pub isp: String,
    pub protocol: String,
    pub port: String,
    pub point: Option<[f64; 2]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowStats {
    pub total: usize,
    pub allow: usize,
    pub blocked: usize,
    pub unique_sources: usize,
}

#[derive(Debug, Serialize)]
pub struct EventsPayload {
    pub events: Vec<Event>,
    pub cursor: Option<String>,
    pub reset: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<HashMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<WindowStats>,
    pub site: Option<[f64; 2]>,
    pub limit: usize,
    pub cutoff: u64,
    pub updated: u64,
}

#[derive(Debug, Clone, Copy)]
struct StatEvent {
    time: u64,
    tag: u8,
}

#[derive(Debug)]
pub struct StatsState {
    events: VecDeque<StatEvent>,
    counts: [usize; 4],
    unique: HashMap<IpAddr, u64>,
}

struct RawEvent<'a> {
    time: u64,
    tag: &'a str,
    ip: IpAddr,
}

impl StatsState {
    fn new() -> Self {
        Self { events: VecDeque::new(), counts: [0; 4], unique: HashMap::new() }
    }

    fn tag_index(tag: &str) -> Option<usize> {
        TAGS.iter().position(|value| *value == tag)
    }

    fn observe(&mut self, time: u64, tag: usize, ip: IpAddr) {
        self.events.push_back(StatEvent { time, tag: tag as u8 });
        self.counts[tag] += 1;
        self.unique
            .entry(ip)
            .and_modify(|last| {
                if time > *last {
                    *last = time;
                }
            })
            .or_insert(time);
    }

    fn observe_raw(&mut self, raw: &RawEvent<'_>) {
        if let Some(tag) = Self::tag_index(raw.tag) {
            self.observe(raw.time, tag, raw.ip);
        }
    }

    pub fn prune(&mut self, cutoff: u64) {
        while let Some(front) = self.events.front() {
            if front.time >= cutoff {
                break;
            }
            let front = self.events.pop_front().unwrap_or(StatEvent { time: 0, tag: 0 });
            let index = front.tag as usize;
            self.counts[index] = self.counts[index].saturating_sub(1);
        }
        self.unique.retain(|_, last| *last >= cutoff);
    }

    pub fn observe_event(&mut self, event: &Event, cutoff: u64) {
        self.prune(cutoff);
        if event.time < cutoff {
            return;
        }
        let Some(tag) = Self::tag_index(&event.tag) else { return };
        let Ok(ip) = event.ip.parse::<IpAddr>() else { return };
        self.observe(event.time, tag, ip);
    }

    pub fn window_stats(&self) -> WindowStats {
        let allow = self.counts[0];
        let total: usize = self.counts.iter().sum();
        WindowStats {
            total,
            allow,
            blocked: total.saturating_sub(allow),
            unique_sources: self.unique.len(),
        }
    }

    pub fn counts_map(&self) -> HashMap<String, usize> {
        TAGS.iter()
            .enumerate()
            .filter(|(index, _)| self.counts[*index] > 0)
            .map(|(index, tag)| ((*tag).to_string(), self.counts[index]))
            .collect()
    }
}

pub fn window_ms(window: &str) -> Option<u64> {
    match window {
        "1m" => Some(60_000),
        "15m" => Some(900_000),
        "1h" => Some(3_600_000),
        "24h" => Some(86_400_000),
        _ => None,
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn run_journal(args: &[String]) -> Result<String, String> {
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["-k", "1", "5", "/usr/bin/journalctl", "-k", "--no-pager", "-o", "json"]);
    command.args(args);
    let output = command.output().map_err(|error| format!("journalctl: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let allowed = output.status.code() == Some(1) && stderr.is_empty();
        if !allowed {
            return Err(if stderr.is_empty() { "journalctl failed".to_string() } else { stderr });
        }
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn value_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
}

fn parse_message(message: &str) -> Option<(&str, IpAddr, String, String)> {
    let rest = message.strip_prefix("NFT-")?;
    let separator = rest.find(char::is_whitespace)?;
    let tag = &rest[..separator];
    if !TAGS.contains(&tag) {
        return None;
    }
    let body = rest[separator..].trim_start();
    let (mut src, mut proto, mut spt, mut dpt) =
        (None, String::new(), String::new(), String::new());
    for token in body.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "SRC" => src = Some(value),
            "PROTO" => proto = value.to_string(),
            "SPT" => spt = value.to_string(),
            "DPT" => dpt = value.to_string(),
            _ => {}
        }
    }
    if is_lan_noise(&proto, &spt, &dpt) {
        return None;
    }
    let ip: IpAddr = src?.parse().ok()?;
    if !is_public_ip(ip) {
        return None;
    }
    Some((tag, ip, proto, dpt))
}

fn parse_raw(entry: &Value) -> Option<RawEvent<'_>> {
    let message = entry.get("MESSAGE")?.as_str()?;
    let (tag, ip, _, _) = parse_message(message)?;
    let time = value_u64(entry.get("__REALTIME_TIMESTAMP")?)? / 1000;
    Some(RawEvent { time, tag, ip })
}

fn parse_event(entry: &Value, data: &IpData) -> Option<Event> {
    let message = entry.get("MESSAGE")?.as_str()?;
    let (tag, ip, proto, port) = parse_message(message)?;
    let cursor = entry.get("__CURSOR")?.as_str()?.to_string();
    let timestamp = value_u64(entry.get("__REALTIME_TIMESTAMP")?)? / 1000;
    let lookup = data.lookup(ip);
    Some(Event {
        id: cursor,
        time: timestamp,
        tag: tag.to_string(),
        ip: ip.to_string(),
        region: lookup.region,
        kind: lookup.kind,
        asn: lookup.asn,
        organization: lookup.organization,
        isp: lookup.isp,
        protocol: proto,
        port,
        point: data.coordinates(ip),
    })
}

fn decode_events(output: &str, data: &IpData) -> Result<(Vec<Event>, Option<String>), String> {
    let mut events = Vec::new();
    let mut next_cursor = None;
    for line in output.lines() {
        if let Some(cursor) = line.strip_prefix("-- cursor: ") {
            let cursor = cursor.trim();
            next_cursor = if cursor.is_empty() { None } else { Some(cursor.to_string()) };
            continue;
        }
        if !line.starts_with('{') {
            continue;
        }
        let entry: Value = serde_json::from_str(line).map_err(|error| format!("journal JSON: {error}"))?;
        if let Some(event) = parse_event(&entry, data) {
            events.push(event);
        }
    }
    Ok((events, next_cursor))
}

pub fn latest_cursor() -> Result<Option<String>, String> {
    let output = run_journal(&[
        "-n".to_string(),
        "1".to_string(),
        "--quiet".to_string(),
        "--output-fields=__CURSOR".to_string(),
    ])?;
    for line in output.lines() {
        if !line.starts_with('{') {
            continue;
        }
        let entry: Value = serde_json::from_str(line).map_err(|error| format!("journal JSON: {error}"))?;
        if let Some(cursor) = entry.get("__CURSOR").and_then(Value::as_str) {
            return Ok(Some(cursor.to_string()));
        }
    }
    Ok(None)
}

pub fn snapshot_with_stats(
    window: &str,
    limit: usize,
    site: Option<[f64; 2]>,
    data: &IpData,
) -> Result<(EventsPayload, StatsState), String> {
    let span = window_ms(window).ok_or_else(|| "invalid window".to_string())?;
    let tail = latest_cursor()?;
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["-k", "1", "10", "/usr/bin/journalctl", "-k", "--no-pager", "-o", "json"]);
    command.arg(format!("--since=-{window}"));
    command.args(["-g", NFT_PATTERN, JOURNAL_FIELDS]);
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("journalctl: {error}"))?;
    let stdout = child.stdout.take().ok_or_else(|| "journalctl stdout 不可用".to_string())?;
    let mut entries: VecDeque<Value> = VecDeque::new();
    let mut state = StatsState::new();
    for line in BufReader::new(stdout).lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("journalctl read: {error}"));
            }
        };
        if !line.starts_with('{') {
            continue;
        }
        let entry: Value = match serde_json::from_str(&line) {
            Ok(entry) => entry,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("journal JSON: {error}"));
            }
        };
        if let Some(raw) = parse_raw(&entry) {
            state.observe_raw(&raw);
            entries.push_back(entry);
            if entries.len() > limit {
                entries.pop_front();
            }
        }
    }
    let status = child.wait().map_err(|error| format!("journalctl wait: {error}"))?;
    if !status.success() && status.code() != Some(1) {
        return Err(format!("journalctl failed: {:?}", status.code()));
    }
    let now = now_ms();
    let cutoff = now.saturating_sub(span);
    state.prune(cutoff);
    let mut events = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(event) = parse_event(&entry, data) {
            if event.time >= cutoff {
                events.push(event);
            }
        }
    }
    let cursor = events.first().map(|event| event.id.clone()).or(tail);
    let counts = state.counts_map();
    let stats = state.window_stats();
    Ok((
        EventsPayload {
            events,
            cursor,
            reset: true,
            counts: Some(counts),
            stats: Some(stats),
            site,
            limit,
            cutoff,
            updated: now,
        },
        state,
    ))
}

pub fn snapshot_payload(
    window: &str,
    limit: usize,
    site: Option<[f64; 2]>,
    data: &IpData,
) -> Result<EventsPayload, String> {
    snapshot_with_stats(window, limit, site, data).map(|(payload, _)| payload)
}

fn valid_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= 1024
        && cursor.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'=' | b';' | b'.' | b':' | b'+' | b'/' | b'-')
        })
}

fn delta_payload(
    window: &str,
    cursor: &str,
    limit: usize,
    site: Option<[f64; 2]>,
    data: &IpData,
) -> Option<EventsPayload> {
    let span = window_ms(window)?;
    if !valid_cursor(cursor) {
        return None;
    }
    let output = run_journal(&[
        format!("--after-cursor={cursor}"),
        "-n".to_string(),
        format!("+{}", limit + 1),
        "-g".to_string(),
        NFT_PATTERN.to_string(),
        JOURNAL_FIELDS.to_string(),
        "--show-cursor".to_string(),
    ])
    .ok()?;
    let (events, next_cursor) = decode_events(&output, data).ok()?;
    if events.len() > limit {
        return None;
    }
    let next_cursor = next_cursor?;
    let now = now_ms();
    let cutoff = now.saturating_sub(span);
    let events = events.into_iter().filter(|event| event.time >= cutoff).collect();
    Some(EventsPayload {
        events,
        cursor: Some(next_cursor),
        reset: false,
        counts: None,
        stats: None,
        site,
        limit,
        cutoff,
        updated: now,
    })
}

pub fn events_payload(
    window: &str,
    cursor: Option<&str>,
    limit: usize,
    site: Option<[f64; 2]>,
    data: &IpData,
) -> Result<EventsPayload, String> {
    if let Some(cursor) = cursor {
        if !cursor.is_empty() {
            if let Some(payload) = delta_payload(window, cursor, limit, site, data) {
                return Ok(payload);
            }
        }
    }
    snapshot_payload(window, limit, site, data)
}
