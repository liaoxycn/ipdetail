use crate::data::{is_unspecified_or_link_local, IpData};
use crate::journal::is_lan_noise;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::IpAddr;
use std::process::{Command, Stdio};

pub fn run_ipdetail(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        let _ = writeln!(std::io::stdout(), "用法：ipdetail <IPv4/IPv6>...");
        let _ = writeln!(std::io::stdout(), "离线 DB-IP City/ASN Lite、PeeringDB、可选 GeoLite2 时区；IP Geolocation by DB-IP (https://db-ip.com)");
        return Ok(());
    }
    if args.is_empty() {
        return Err("需要至少一个 IPv4 或 IPv6 地址（--help 查看用法）".to_string());
    }
    let mut addresses = Vec::with_capacity(args.len());
    for value in args {
        let ip: IpAddr = value.parse().map_err(|_| format!("无效的 IP 地址：{value}"))?;
        addresses.push(ip);
    }
    let data = IpData::open()?;
    let mut output = String::new();
    for ip in addresses {
        output.push_str(&detail_text(&data, ip));
    }
    let mut stdout = std::io::stdout().lock();
    match stdout.write_all(output.as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn detail_text(data: &IpData, ip: IpAddr) -> String {
    let lookup = data.lookup(ip);
    let mut out = String::new();
    out.push_str(&format!("IP：{ip} (IPv{})\n", if ip.is_ipv4() { 4 } else { 6 }));
    out.push_str(&format!("归属：{} {}\n", lookup.region, lookup.source));
    if !lookup.isp.is_empty() {
        out.push_str(&format!("运营机构：{}\n", lookup.isp));
    }
    let label = if !lookup.category.is_empty() {
        "PeeringDB".to_string()
    } else if lookup.kind != "类型未知" && lookup.kind != "非公网" {
        "名称推测".to_string()
    } else {
        String::new()
    };
    if label.is_empty() {
        out.push_str(&format!("网络：{}\n", lookup.kind));
    } else {
        out.push_str(&format!("网络：{} ({label})\n", lookup.kind));
    }
    out.push_str(&format!("ASN：{}  {}\n", lookup.asn, lookup.organization));
    out.push_str(&format!("ASN 网段：{}\n", lookup.network));
    out.push_str(&format!("时区：{}\n", lookup.timezone));
    if let Some([longitude, latitude]) = data.coordinates(ip) {
        out.push_str(&format!("估算坐标：{longitude:.4}° / {latitude:.4}°\n"));
    }
    out
}

pub fn run_dashboard_service(args: &[String]) -> Result<(), String> {
    crate::server::run_service(args)
}

pub fn run_validate_data(args: &[String]) -> Result<(), String> {
    let dir = args.first().ok_or_else(|| "用法：ipdetail validate-data <目录>".to_string())?;
    crate::data::validate_update_dir(std::path::Path::new(dir))
}

pub fn run_fwlog(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        let _ = writeln!(std::io::stdout(), "用法：fwlog [live|allow|drop|all|today|top|stat|<条数>] [allow|drop]");
        return Ok(());
    }
    if args.len() > 2 {
        return Err("参数过多（--help 查看用法）".to_string());
    }
    let mut mode = args.first().cloned().unwrap_or_else(|| "live".to_string());
    let mut verdict = args.get(1).cloned();
    if let Some(value) = &verdict {
        if value != "allow" && value != "drop" {
            return Err("verdict 只能为 allow 或 drop".to_string());
        }
    }
    if mode == "allow" || mode == "drop" {
        verdict = Some(mode.clone());
        mode = "live".to_string();
    }
    if mode == "stat" {
        return fwlog_stat();
    }
    let tags = match verdict.as_deref() {
        None => "ALLOW|NONCN4|IPV6|DEFAULT",
        Some("allow") => "ALLOW",
        Some("drop") => "NONCN4|IPV6|DEFAULT",
        _ => "ALLOW|NONCN4|IPV6|DEFAULT",
    };
    let numeric = if mode != "live" && mode != "all" && mode != "today" && mode != "top" {
        let count: usize = mode.parse().map_err(|_| "需要 live/all/today/stat/top 或 1–10000".to_string())?;
        if !(1..=10_000).contains(&count) {
            return Err("需要 live/all/today/stat/top 或 1–10000".to_string());
        }
        Some(count)
    } else {
        None
    };

    let mut journal_args: Vec<String> = vec![
        "-k".to_string(),
        "--no-pager".to_string(),
        "-o".to_string(),
        "short-iso".to_string(),
        "-g".to_string(),
        format!("NFT-({tags}) "),
    ];
    match mode.as_str() {
        "live" | "all" => journal_args.push("-f".to_string()),
        "today" | "top" => {
            journal_args.push("--since".to_string());
            journal_args.push("today".to_string());
        }
        _ => {
            journal_args.push("-r".to_string());
        }
    }

    let data = IpData::open()?;
    let mut child = Command::new("/usr/bin/journalctl")
        .args(&journal_args)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("journalctl: {error}"))?;
    let stdout = child.stdout.take().ok_or_else(|| "journalctl stdout unavailable".to_string())?;
    let reader = BufReader::new(stdout);
    let mut recent: Vec<String> = Vec::new();
    let mut counts: HashMap<IpAddr, usize> = HashMap::new();
    let mut output = std::io::stdout().lock();
    let mut killed = false;

    for line in reader.lines() {
        let Ok(line) = line else { break };
        let Some((stamp, tag, ip, proto, dst)) = parse_log_line(&line) else {
            continue;
        };
        if mode != "all" && is_unspecified_or_link_local(ip) {
            continue;
        }
        if mode == "top" {
            *counts.entry(ip).or_insert(0) += 1;
            continue;
        }
        let row = format!("{} {:<7} {:<6} {:<8} {}", stamp, tag, proto, dst, data.brief(ip));
        if let Some(limit) = numeric {
            recent.push(row);
            if recent.len() >= limit {
                let _ = child.kill();
                killed = true;
                break;
            }
        } else {
            if writeln!(output, "{row}").is_err() {
                let _ = child.kill();
                killed = true;
                break;
            }
            let _ = output.flush();
        }
    }
    drop(output);
    let status = child.wait().map_err(|error| format!("journalctl: {error}"))?;
    if !killed {
        if let Some(code) = status.code() {
            if code != 0 && code != 1 {
                return Err(format!("journalctl exited with status {code}"));
            }
        }
    }
    let mut final_output = std::io::stdout().lock();
    for row in recent.iter().rev() {
        if writeln!(final_output, "{row}").is_err() {
            return Ok(());
        }
    }
    let mut ranked: Vec<(IpAddr, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    for (ip, count) in ranked.into_iter().take(20) {
        if writeln!(final_output, "{:5}  {}", count, data.brief(ip)).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

fn parse_log_line(line: &str) -> Option<(String, String, IpAddr, String, String)> {
    let (prefix, after) = line.split_once("NFT-")?;
    let stamp = prefix.get(..19).unwrap_or(prefix).replace('T', " ");
    let separator = after.find(char::is_whitespace)?;
    let tag = after[..separator].to_string();
    let rest = after[separator..].trim_start();
    let mut src = None;
    let mut proto = String::new();
    let mut spt = String::new();
    let mut dpt = String::new();
    let mut type_field = String::new();
    for token in rest.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "SRC" => src = Some(value),
            "PROTO" => proto = value.to_string(),
            "SPT" => spt = value.to_string(),
            "DPT" => dpt = value.to_string(),
            "TYPE" => type_field = value.to_string(),
            _ => {}
        }
    }
    let proto = if proto.is_empty() { "-".to_string() } else { proto };
    if is_lan_noise(&proto, &spt, &dpt) {
        return None;
    }
    let ip: IpAddr = src?.parse().ok()?;
    let dst = if !dpt.is_empty() {
        dpt
    } else if !type_field.is_empty() {
        format!("type={type_field}")
    } else {
        String::new()
    };
    Some((stamp, tag, ip, proto, dst))
}

fn fwlog_stat() -> Result<(), String> {
    let output = Command::new("/usr/sbin/nft")
        .args(["-t", "list", "ruleset"])
        .output()
        .map_err(|error| format!("nft: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut stdout = std::io::stdout().lock();
    for line in text.lines() {
        let Some((_, rest)) = line.split_once("counter packets ") else {
            continue;
        };
        let Some((packets, rest)) = rest.split_once(' ') else {
            continue;
        };
        let Some(rest) = rest.strip_prefix("bytes ") else {
            continue;
        };
        let Some((size, _)) = rest.split_once(' ') else {
            continue;
        };
        let Some(tag_start) = line.find("log prefix \"NFT-") else {
            continue;
        };
        let bytes = &line.as_bytes()[tag_start + "log prefix \"NFT-".len()..];
        let tag_len = bytes.iter().take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_').count();
        if tag_len == 0 {
            continue;
        }
        let kind = &line[tag_start + "log prefix \"NFT-".len()..tag_start + "log prefix \"NFT-".len() + tag_len];
        let (Ok(packets), Ok(size)) = (packets.parse::<u64>(), size.parse::<u64>()) else {
            continue;
        };
        if writeln!(stdout, "{kind:<8} {packets:>10} 包 {size:>12} 字节").is_err() {
            return Ok(());
        }
    }
    Ok(())
}
