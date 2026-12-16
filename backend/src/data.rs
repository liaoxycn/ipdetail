use maxminddb::Reader;
use memmap2::Mmap;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use std::path::Path;

pub const DEFAULT_DATA_DIR: &str = "/usr/share/GeoIP";
const PLACE_ZH: &str = include_str!("../data/place_zh.tsv");

#[derive(Debug, Clone, Serialize)]
pub struct Detail {
    pub ip: String,
    pub region: String,
    pub kind: String,
    pub asn: String,
    pub organization: String,
    pub network: String,
    pub timezone: String,
    pub accuracy_km: Option<u32>,
    pub isp: String,
    pub source: String,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 2]>,
}

#[derive(Debug, Clone)]
pub struct Lookup {
    pub region: String,
    pub kind: String,
    pub asn: String,
    pub organization: String,
    pub network: String,
    pub timezone: String,
    pub accuracy_km: Option<u32>,
    pub isp: String,
    pub source: String,
    pub category: String,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Names {
    #[serde(rename = "zh-CN")]
    zh_cn: Option<String>,
    en: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Place {
    iso_code: Option<String>,
    names: Option<Names>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Location {
    latitude: Option<f64>,
    longitude: Option<f64>,
    time_zone: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct CityRecord {
    country: Option<Place>,
    subdivisions: Option<Vec<Place>>,
    city: Option<Place>,
    location: Option<Location>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct AsnRecord {
    autonomous_system_number: Option<u32>,
    autonomous_system_organization: Option<String>,
}

pub struct IpData {
    dbip: Reader<Mmap>,
    asn: Reader<Mmap>,
    city: Option<Reader<Mmap>>,
    networks: HashMap<u32, String>,
    place_zh: HashMap<String, String>,
}

impl IpData {
    pub fn open() -> Result<Self, String> {
        let dir = std::env::var("IPDETAIL_DATA_DIR").unwrap_or_else(|_| DEFAULT_DATA_DIR.to_string());
        Self::open_dir(Path::new(&dir))
    }

    pub fn open_dir(dir: &Path) -> Result<Self, String> {
        let dbip = open_db(dir, "dbip.mmdb")?;
        let asn = open_db(dir, "dbip-asn.mmdb")?;
        // GeoLite2 is retained only as an optional timezone source; location and coordinates
        // come exclusively from the current DB-IP City Lite database.
        let city = Reader::open_mmap(dir.join("GeoLite2-City.mmdb")).ok();

        let mut networks = HashMap::new();
        let peering_path = dir.join("peering.tsv");
        let peering = fs::read_to_string(&peering_path)
            .map_err(|e| format!("cannot read {}: {e}", peering_path.display()))?;
        for line in peering.lines() {
            if let Some((asn, category)) = line.split_once('\t') {
                if let Ok(asn) = asn.parse::<u32>() {
                    if !category.is_empty() {
                        networks.insert(asn, category.to_string());
                    }
                }
            }
        }

        Ok(Self {
            dbip,
            asn,
            city,
            networks,
            place_zh: load_place_zh(),
        })
    }

    pub fn lookup(&self, ip: IpAddr) -> Lookup {
        if !is_public_ip(ip) {
            return Lookup {
                region: "本地/特殊地址".to_string(),
                kind: "非公网".to_string(),
                asn: "-".to_string(),
                organization: "-".to_string(),
                network: "-".to_string(),
                timezone: "-".to_string(),
                accuracy_km: None,
                isp: String::new(),
                source: String::new(),
                category: String::new(),
            };
        }

        let city = self.dbip.lookup::<CityRecord>(ip).ok().unwrap_or_default();
        let timezone = self
            .city
            .as_ref()
            .and_then(|reader| reader.lookup::<CityRecord>(ip).ok())
            .and_then(|record| record.location)
            .and_then(|location| location.time_zone)
            .unwrap_or_else(|| "-".to_string());

        let asn_lookup = self.asn.lookup_prefix::<AsnRecord>(ip).ok();
        let asn_record = asn_lookup.as_ref().map(|(record, _)| record).cloned().unwrap_or_default();
        let network = asn_lookup
            .as_ref()
            .map(|(_, bits)| network_cidr(ip, *bits))
            .unwrap_or_else(|| "-".to_string());
        let organization = asn_record
            .autonomous_system_organization
            .clone()
            .unwrap_or_else(|| "-".to_string());
        let asn_number = asn_record.autonomous_system_number;
        let asn = asn_number
            .map(|number| format!("AS{number}"))
            .unwrap_or_else(|| "-".to_string());

        let country_place = city.country.as_ref();
        let country_code = country_place
            .and_then(|place| place.iso_code.clone())
            .unwrap_or_default();
        let country_name = self.country_name(country_place, &country_code);
        let mut region_parts = Vec::new();
        if !country_name.is_empty() {
            region_parts.push(country_name);
        }
        for subdivision in city.subdivisions.as_deref().unwrap_or(&[]) {
            let english = place_english(subdivision);
            if english.is_empty() {
                continue;
            }
            region_parts.push(self.translate_place("s", &country_code, &english));
        }
        if let Some(place) = &city.city {
            let english = place_english(place);
            if !english.is_empty() {
                region_parts.push(self.translate_place("c", &country_code, &english));
            }
        }
        let joined = join_unique(&region_parts);
        let region = if joined.is_empty() { "归属未知".to_string() } else { joined };

        let raw_category = asn_number
            .and_then(|number| self.networks.get(&number))
            .cloned()
            .unwrap_or_default();
        let category = if raw_category.is_empty() {
            String::new()
        } else {
            raw_category
                .split(',')
                .map(|part| type_label(part).unwrap_or(part).to_string())
                .collect::<Vec<_>>()
                .join("、")
        };
        let isp = if country_code.eq_ignore_ascii_case("CN") {
            operator_label(&organization)
        } else {
            String::new()
        };
        let mut kind = if category.is_empty() {
            usage(&format!("{organization} {isp}"))
        } else {
            category.clone()
        };
        if category.is_empty() && kind == "类型未知" && contains_operator(&isp) {
            kind = "运营商网(家宽未明)".to_string();
        }

        Lookup {
            region,
            kind,
            asn,
            organization,
            network,
            timezone,
            accuracy_km: None,
            isp,
            source: "DB-IP Lite".to_string(),
            category,
        }
    }

    pub fn coordinates(&self, ip: IpAddr) -> Option<[f64; 2]> {
        if !is_public_ip(ip) {
            return None;
        }
        let record = self.dbip.lookup::<CityRecord>(ip).ok()?;
        let location = record.location?;
        match (location.longitude, location.latitude) {
            (Some(longitude), Some(latitude)) => Some([longitude, latitude]),
            _ => None,
        }
    }

    pub fn detail(&self, ip: IpAddr) -> Detail {
        let lookup = self.lookup(ip);
        let mut detail = Detail {
            ip: ip.to_string(),
            region: lookup.region,
            kind: lookup.kind,
            asn: lookup.asn,
            organization: lookup.organization,
            network: lookup.network,
            timezone: lookup.timezone,
            accuracy_km: lookup.accuracy_km,
            isp: lookup.isp,
            source: lookup.source,
            category: lookup.category,
            point: None,
        };
        if is_public_ip(ip) {
            detail.point = self.coordinates(ip);
        }
        detail
    }

    pub fn brief(&self, ip: IpAddr) -> String {
        let lookup = self.lookup(ip);
        let mut kind = lookup.kind;
        if !lookup.isp.is_empty() && lookup.isp != lookup.organization {
            kind = format!("{} {}", lookup.isp, kind);
        }
        let value = format!("{}  {}  {}  {} {}", ip, lookup.region, kind, lookup.asn, lookup.organization);
        value.trim_end_matches([' ', '-']).to_string()
    }

    fn country_name(&self, place: Option<&Place>, country_code: &str) -> String {
        if let Some(place) = place {
            if let Some(names) = &place.names {
                if let Some(zh) = &names.zh_cn {
                    if !zh.is_empty() {
                        return zh.clone();
                    }
                }
            }
        }
        if !country_code.is_empty() {
            let key = format!("n\t{}\t", country_code.to_ascii_uppercase());
            if let Some(value) = self.place_zh.get(&key) {
                return value.clone();
            }
        }
        place.map(place_english).unwrap_or_default()
    }

    fn translate_place(&self, kind: &str, country_code: &str, name: &str) -> String {
        if name.chars().any(is_cjk) {
            return name.to_string();
        }
        let cc = country_code.to_ascii_uppercase();
        let candidates = translation_candidates(name);
        for candidate in &candidates {
            if let Some(value) = self.place_zh.get(&format!("{kind}\t{cc}\t{candidate}")) {
                return value.clone();
            }
        }
        for candidate in &candidates {
            if let Some(value) = self.place_zh.get(&format!("{kind}\t*\t{candidate}")) {
                return value.clone();
            }
        }
        name.to_string()
    }
}

fn open_db(dir: &Path, name: &str) -> Result<Reader<Mmap>, String> {
    let path = dir.join(name);
    Reader::open_mmap(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))
}

fn load_place_zh() -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in PLACE_ZH.lines() {
        let mut parts = line.splitn(4, '\t');
        let (Some(kind), Some(cc), Some(name), Some(value)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        map.insert(format!("{kind}\t{cc}\t{name}"), value.to_string());
    }
    map
}

fn place_english(place: &Place) -> String {
    let Some(names) = &place.names else {
        return String::new();
    };
    if let Some(value) = &names.en {
        if !value.is_empty() {
            return value.clone();
        }
    }
    names.zh_cn.clone().unwrap_or_default()
}

fn is_cjk(character: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&character)
}

fn translation_candidates(name: &str) -> Vec<String> {
    let base = name.trim().to_lowercase();
    let mut output: Vec<String> = Vec::new();
    let add = |output: &mut Vec<String>, value: &str| {
        let value = value.trim();
        if !value.is_empty() && !output.iter().any(|item| item == value) {
            output.push(value.to_string());
        }
    };
    add(&mut output, &base);
    if let Some((prefix, _)) = base.split_once(" (") {
        add(&mut output, prefix);
    }
    let snapshot = output.clone();
    for value in &snapshot {
        if value.ends_with(')') {
            if let Some((prefix, _)) = value.split_once(" (") {
                add(&mut output, prefix);
            }
        }
        for suffix in [
            " county",
            " province",
            " district",
            " region",
            " prefecture",
            " autonomous region",
            " oblast",
            " krai",
            " republic",
            " okrug",
        ] {
            if let Some(prefix) = value.strip_suffix(suffix) {
                add(&mut output, prefix);
            }
        }
        if let Some(rest) = value.strip_prefix("st.-") {
            add(&mut output, &format!("st. {rest}"));
            add(&mut output, &format!("st {rest}"));
        }
        if let Some(rest) = value.strip_prefix("saint ") {
            add(&mut output, &format!("st {rest}"));
            add(&mut output, &format!("st. {rest}"));
        }
    }
    output
}

fn join_unique(parts: &[String]) -> String {
    let mut unique: Vec<&str> = Vec::new();
    for part in parts {
        let value = part.as_str();
        if !value.is_empty() && !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique.join("/")
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            let special = o[0] == 0
                || o[0] == 10
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || o[0] == 127
                || (o[0] == 169 && o[1] == 254)
                || (o[0] == 172 && (o[1] & 0xf0) == 16)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 192 && o[1] == 0 && o[2] == 2)
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)
                || (o[0] == 203 && o[1] == 0 && o[2] == 113)
                || o[0] >= 224;
            !special
        }
        IpAddr::V6(v6) => {
            let o = v6.octets();
            let first_segment = u16::from_be_bytes([o[0], o[1]]);
            let second_segment = u16::from_be_bytes([o[2], o[3]]);
            let special = v6.is_loopback()
                || v6.is_unspecified()
                || o[0] == 0xff
                || (o[0] == 0xfe && (o[1] & 0xc0) == 0x80)
                || (o[0] & 0xfe) == 0xfc
                || (first_segment == 0x2001 && second_segment == 0x0db8);
            !special
        }
    }
}

pub fn validate_update_dir(dir: &Path) -> Result<(), String> {
    for name in ["dbip.mmdb", "dbip-asn.mmdb"] {
        let path = dir.join(name);
        let reader = Reader::open_mmap(&path).map_err(|error| format!("invalid {name}: {error}"))?;
        let test_ip: IpAddr = "1.1.1.1".parse().map_err(|_| "invalid test IP".to_string())?;
        if reader.lookup::<serde_json::Value>(test_ip).is_err() {
            return Err(format!("invalid lookup in {name}"));
        }
    }
    let peering = fs::read_to_string(dir.join("peering.tsv")).map_err(|error| format!("peering.tsv: {error}"))?;
    let valid_lines = peering
        .lines()
        .filter(|line| line.split_once('\t').map_or(false, |(asn, category)| asn.parse::<u32>().is_ok() && !category.is_empty()))
        .count();
    if valid_lines < 10_000 {
        return Err("incomplete PeeringDB".to_string());
    }
    Ok(())
}

pub fn is_unspecified_or_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_unspecified() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let o = v6.octets();
            v6.is_unspecified() || (o[0] == 0xfe && (o[1] & 0xc0) == 0x80)
        }
    }
}

fn network_cidr(ip: IpAddr, bits: usize) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let bits = bits.min(32);
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            let net = std::net::Ipv4Addr::from(u32::from(v4) & mask);
            format!("{net}/{bits}")
        }
        IpAddr::V6(v6) => {
            let bits = bits.min(128);
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            let net = std::net::Ipv6Addr::from(u128::from(v6) & mask);
            format!("{net}/{bits}")
        }
    }
}

fn type_label(kind: &str) -> Option<&'static str> {
    match kind {
        "Cable/DSL/ISP" => Some("接入运营商"),
        "NSP" => Some("骨干/网络服务商"),
        "Network Services" => Some("网络服务"),
        "Content" => Some("内容网络"),
        "Educational/Research" => Some("教育科研"),
        "Enterprise" => Some("企业"),
        "Government" => Some("政府"),
        "Non-Profit" => Some("非营利机构"),
        "Route Collector" => Some("路由采集"),
        "Route Server" => Some("路由服务器"),
        _ => None,
    }
}

fn usage(org: &str) -> String {
    let lower = org.to_lowercase();
    for word in [
        "hosting", "datacenter", "data center", "cloud", "amazon", "digitalocean",
        "hetzner", "vultr", "ovh", "linode", "leaseweb", "alibaba", "tencent", "contabo",
    ] {
        if lower.contains(word) {
            return "疑似云/IDC".to_string();
        }
    }
    for word in [
        "telecom", "unicom", "mobile", "broadband", "chinanet", "comcast", "china net",
        "cable", "communications",
    ] {
        if lower.contains(word) {
            return "运营商网(家宽未明)".to_string();
        }
    }
    "类型未知".to_string()
}

fn contains_operator(value: &str) -> bool {
    ["电信", "移动", "联通", "广电"].iter().any(|word| value.contains(word))
}

fn operator_label(organization: &str) -> String {
    let lower = organization.to_lowercase();
    if lower.contains("unicom") {
        "中国联通".to_string()
    } else if lower.contains("chinanet") || lower.contains("china telecom") {
        "中国电信".to_string()
    } else if lower.contains("china mobile") {
        "中国移动".to_string()
    } else if lower.contains("cernet") {
        "中国教育网".to_string()
    } else {
        String::new()
    }
}
