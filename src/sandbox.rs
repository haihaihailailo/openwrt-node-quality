use crate::config::{now_unix, Paths, PROBE_SLOTS};
use crate::hook::{expand_quality_tiers, probe_group_name, probe_listener_name, quote_yaml11_ambiguous_scalars};
#[cfg(unix)]
use crate::mihomo::clash_pid;
use crate::mihomo::{is_loopback_port_open, MihomoClient, ProbeSlot};
use crate::model::{is_info_node, DiscoveredNode, OrderDocument, TARGET_REGIONS};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::process::CommandExt;

pub const OTHER_REGION: &str = "其他";
pub const OTHER_MANUAL_GROUP: &str = "其他节点";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvailableProfile {
    pub name: String,
    pub file_name: String,
    pub is_active: bool,
    pub has_order: bool,
    pub updated_at: String,
    pub node_count: usize,
    pub valid_quality: usize,
    pub size_bytes: u64,
}

pub fn validate_profile_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err("订阅名称为空或过长".into());
    }
    if trimmed.starts_with('.')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(format!("非法订阅名称: {trimmed}"));
    }
    Ok(())
}

fn strip_yaml_ext(fname: &str) -> Option<&str> {
    fname
        .strip_suffix(".yaml")
        .or_else(|| fname.strip_suffix(".yml"))
        .or_else(|| fname.strip_suffix(".YAML"))
        .or_else(|| fname.strip_suffix(".YML"))
}

pub fn discover_available_profiles(paths: &Paths, active_profile: &str) -> Vec<AvailableProfile> {
    let dir = paths.openclash_config_dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut out: Vec<AvailableProfile> = Vec::new();
    let mut seen = HashSet::new();

    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if !meta.file_type().is_file() || meta.len() == 0 {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname.starts_with('.') {
            continue;
        }
        let Some(stem) = strip_yaml_ext(fname) else {
            continue;
        };
        if validate_profile_name(stem).is_err() {
            continue;
        }
        if !seen.insert(stem.to_string()) {
            continue;
        }

        let order_doc = fs::read_to_string(paths.order_file(stem))
            .ok()
            .and_then(|raw| serde_json::from_str::<OrderDocument>(&raw).ok());

        let (has_order, updated_at, node_count, valid_quality) = match order_doc {
            Some(doc) => (
                true,
                doc.updated_at,
                doc.stats.total,
                doc.stats.valid_quality,
            ),
            None => (false, String::new(), 0, 0),
        };

        out.push(AvailableProfile {
            name: stem.to_string(),
            file_name: fname.to_string(),
            is_active: !active_profile.is_empty() && stem == active_profile,
            has_order,
            updated_at,
            node_count,
            valid_quality,
            size_bytes: meta.len(),
        });
    }

    out.sort_by(|a, b| {
        b.is_active
            .cmp(&a.is_active)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

pub fn resolve_profile_config_path(paths: &Paths, profile: &str) -> Result<PathBuf, String> {
    validate_profile_name(profile)?;
    let dir = paths.openclash_config_dir();
    for ext in ["yaml", "yml", "YAML", "YML"] {
        let cand = dir.join(format!("{profile}.{ext}"));
        if let Ok(meta) = fs::symlink_metadata(&cand) {
            if meta.file_type().is_file() && meta.len() > 0 {
                return Ok(cand);
            }
        }
    }
    Err(format!(
        "在 {} 中未找到订阅「{profile}」对应的配置文件",
        dir.display()
    ))
}

fn contains_word_ascii(upper: &str, code: &str) -> bool {
    let bytes = upper.as_bytes();
    let needle = code.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    for i in 0..=(bytes.len() - needle.len()) {
        if &bytes[i..i + needle.len()] == needle {
            let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let right_ok =
                i + needle.len() == bytes.len() || !bytes[i + needle.len()].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

/// 通用按节点名称识别地区（与公共基线一致，未命中 6 大核心地区则归入「其他」）
pub fn classify_region_from_name(
    name: &str,
) -> (&'static str, &'static str, &'static str, Option<&'static str>) {
    let upper = name.to_ascii_uppercase();
    // 香港
    if name.contains("香港")
        || name.contains("🇭🇰")
        || upper.contains("HONG KONG")
        || upper.contains("HONGKONG")
        || contains_word_ascii(&upper, "HK")
        || contains_word_ascii(&upper, "HKG")
    {
        let s = &TARGET_REGIONS[0];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    // 台湾
    if name.contains("台湾")
        || name.contains("台灣")
        || name.contains("台北")
        || name.contains("新北")
        || name.contains("彰化")
        || name.contains("🇹🇼")
        || upper.contains("TAIWAN")
        || contains_word_ascii(&upper, "TW")
        || contains_word_ascii(&upper, "TPE")
    {
        let s = &TARGET_REGIONS[1];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    // 日本
    if name.contains("日本")
        || name.contains("东京")
        || name.contains("東京")
        || name.contains("大阪")
        || name.contains("埼玉")
        || name.contains("奈良")
        || name.contains("🇯🇵")
        || upper.contains("JAPAN")
        || upper.contains("TOKYO")
        || upper.contains("OSAKA")
        || contains_word_ascii(&upper, "JP")
        || contains_word_ascii(&upper, "JPN")
        || contains_word_ascii(&upper, "NRT")
        || contains_word_ascii(&upper, "KIX")
    {
        let s = &TARGET_REGIONS[2];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    // 新加坡
    if name.contains("新加坡")
        || name.contains("狮城")
        || name.contains("獅城")
        || name.contains("🇸🇬")
        || upper.contains("SINGAPORE")
        || contains_word_ascii(&upper, "SG")
        || contains_word_ascii(&upper, "SGP")
        || contains_word_ascii(&upper, "SIN")
    {
        let s = &TARGET_REGIONS[3];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    // 美国
    if name.contains("美国")
        || name.contains("美國")
        || name.contains("洛杉矶")
        || name.contains("圣何塞")
        || name.contains("西雅图")
        || name.contains("纽约")
        || name.contains("硅谷")
        || name.contains("达拉斯")
        || name.contains("芝加哥")
        || name.contains("凤凰城")
        || name.contains("俄勒冈")
        || name.contains("弗吉尼亚")
        || name.contains("🇺🇸")
        || upper.contains("UNITED STATES")
        || upper.contains("AMERICA")
        || contains_word_ascii(&upper, "US")
        || contains_word_ascii(&upper, "USA")
        || contains_word_ascii(&upper, "LAX")
        || contains_word_ascii(&upper, "SJC")
        || contains_word_ascii(&upper, "SEA")
    {
        let s = &TARGET_REGIONS[4];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    // 越南
    if name.contains("越南")
        || name.contains("胡志明")
        || name.contains("河内")
        || name.contains("🇻🇳")
        || upper.contains("VIETNAM")
        || contains_word_ascii(&upper, "VN")
        || contains_word_ascii(&upper, "VNM")
        || contains_word_ascii(&upper, "SGN")
        || contains_word_ascii(&upper, "HAN")
    {
        let s = &TARGET_REGIONS[5];
        return (s.region, s.manual_group, s.auto_group, s.ai_group);
    }
    (OTHER_REGION, OTHER_MANUAL_GROUP, "", None)
}

fn s_key(k: &str) -> Value {
    Value::String(k.to_string())
}

fn is_ip_literal(s: &str) -> bool {
    s.parse::<std::net::IpAddr>().is_ok()
}

fn normalize_domain(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return None;
    }
    let clean = trimmed.trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() || is_ip_literal(&clean) || !clean.contains('.') {
        return None;
    }
    if clean.split('.').all(|lbl| {
        !lbl.is_empty()
            && lbl.len() <= 63
            && !lbl.starts_with('-')
            && !lbl.ends_with('-')
            && lbl
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        Some(clean)
    } else {
        None
    }
}

fn extract_host_from_dns_url(raw: &str) -> String {
    let base = raw.split('#').next().unwrap_or("").trim();
    let without_scheme = if let Some((_, rest)) = base.split_once("://") {
        rest
    } else {
        base
    };
    let host_port = without_scheme.split('/').next().unwrap_or("");
    if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .unwrap_or("")
            .trim_start_matches('[')
            .to_ascii_lowercase()
    } else {
        host_port
            .split(':')
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase()
    }
}

fn extract_dedicated_proxy_dns(root_map: &Mapping) -> Vec<String> {
    const PUBLIC_HOSTS: &[&str] = &[
        "223.5.5.5",
        "223.6.6.6",
        "119.29.29.29",
        "114.114.114.114",
        "1.12.12.12",
        "120.53.53.53",
        "180.76.76.76",
        "8.8.8.8",
        "8.8.4.4",
        "1.1.1.1",
        "1.0.0.1",
        "dns.alidns.com",
        "doh.pub",
        "dns.google",
        "cloudflare-dns.com",
        "dns.quad9.net",
        "localhost",
        "0.0.0.0",
    ];

    let mut kept = Vec::new();
    let mut seen = HashSet::new();
    let Some(dns_map) = root_map.get(s_key("dns")).and_then(Value::as_mapping) else {
        return kept;
    };
    let Some(raw_list) = dns_map
        .get(s_key("proxy-server-nameserver"))
        .and_then(Value::as_sequence)
    else {
        return kept;
    };

    for item in raw_list {
        let Some(u) = item.as_str().map(str::trim) else {
            continue;
        };
        if u.is_empty() || u == "system" || u.starts_with("dhcp://") {
            continue;
        }
        let frag = u.split_once('#').map(|(_, f)| f);
        if let Some(f) = frag {
            if !f.is_empty() && f != "DIRECT" {
                continue;
            }
        }
        let host = extract_host_from_dns_url(u);
        if host.is_empty()
            || PUBLIC_HOSTS.contains(&host.as_str())
            || host.starts_with("127.")
            || host == "::1"
        {
            continue;
        }
        let clean = u.split('#').next().unwrap_or(u).trim().to_string();
        if seen.insert(clean.clone()) {
            kept.push(clean);
        }
    }
    kept
}

fn expand_hosts_aliases(proxies: &mut [Value], hosts_map: Option<&Mapping>) {
    let Some(hm) = hosts_map else { return };
    let mut domain_map: HashMap<String, String> = HashMap::new();
    for (k, v) in hm {
        let Some(ks) = k.as_str().and_then(normalize_domain) else {
            continue;
        };
        if let Some(vs) = v.as_str().and_then(normalize_domain) {
            domain_map.insert(ks, vs);
        }
    }
    if domain_map.is_empty() {
        return;
    }

    for p in proxies.iter_mut() {
        let Some(pm) = p.as_mapping_mut() else {
            continue;
        };
        let Some(orig_raw) = pm.get(s_key("server")).and_then(Value::as_str) else {
            continue;
        };
        let Some(mut cur) = normalize_domain(orig_raw) else {
            continue;
        };
        let mut visited = HashSet::new();
        let mut changed = false;
        for _ in 0..16 {
            if !visited.insert(cur.clone()) {
                break;
            }
            if let Some(next) = domain_map.get(&cur) {
                cur = next.clone();
                changed = true;
            } else {
                break;
            }
        }
        if changed {
            pm.insert(s_key("server"), Value::String(cur));
        }
    }
}

/// 根据目标订阅 YAML 在内存中构造仅回环、无端口冲突的隔离沙盒配置
pub fn prepare_sandbox_yaml(
    raw_yaml: &str,
    ctrl_port: u16,
    secret: &str,
    probe_ports: &[u16],
) -> Result<(String, Vec<DiscoveredNode>), String> {
    if probe_ports.is_empty() {
        return Err("沙盒探测端口列表为空".into());
    }
    let parsed: Value =
        serde_yaml::from_str(raw_yaml).map_err(|e| format!("解析目标订阅 YAML 失败: {e}"))?;
    let root_map = parsed
        .as_mapping()
        .ok_or_else(|| "目标订阅根节点必须是 YAML 映射".to_string())?;

    let mut proxies: Vec<Value> = root_map
        .get(s_key("proxies"))
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();

    if proxies.is_empty() {
        return Err("目标订阅未包含任何 proxies 节点".into());
    }

    // 1. 通用 hosts 精确域名别名展开（与公共基线一致，不硬编码机场）
    let hosts_map = root_map.get(s_key("hosts")).and_then(Value::as_mapping);
    expand_hosts_aliases(&mut proxies, hosts_map);

    // Explicit groups constrain both manual membership and legacy name-based
    // discovery. They may assign different subsets to regular and AI routes.
    let mut groups = root_map.get("proxy-groups").and_then(Value::as_sequence)
        .cloned().unwrap_or_default();
    let leaf_names = proxies.iter().filter_map(|p| p.get("name").and_then(Value::as_str))
        .map(str::to_string).collect::<HashSet<_>>();
    expand_quality_tiers(&mut groups, &leaf_names)?;
    let mut declared = HashMap::new();
    let mut limits = HashMap::new();
    let mut automatic = HashSet::new();
    let has_providers = root_map.get("proxy-providers").and_then(Value::as_mapping)
        .is_some_and(|p| !p.is_empty());
    for group in groups.iter().filter_map(Value::as_mapping) {
        let Some(name) = group.get("name").and_then(Value::as_str) else { continue };
        if !(name.ends_with("节点") || name.ends_with("-自动")) {
            continue;
        }
        if matches!(group.get("type").and_then(Value::as_str), Some("url-test" | "fallback")) {
            automatic.insert(name);
        }
        let members = crate::membership::allowed(group, &leaf_names, has_providers);
        limits.insert(name, members.unwrap_or_default());
    }
    for group in &groups {
        if group.get("type").and_then(Value::as_str) != Some("select") {
            continue;
        }
        let Some(manual) = group.get("name").and_then(Value::as_str) else { continue };
        let Some(region) = manual.strip_suffix("节点").filter(|r| !r.is_empty()) else { continue };
        let auto = format!("{region}-自动");
        let ai = format!("{region}-AI-自动");
        let has_auto = automatic.contains(auto.as_str());
        let has_ai = automatic.contains(ai.as_str());
        if !has_auto && !has_ai { continue; }
        let Some(members) = limits.get(manual) else { continue };
        for name in members {
            declared.entry(name.as_str()).or_insert_with(|| (
                region.to_string(), manual.to_string(),
                if has_auto { auto.clone() } else { String::new() },
                has_ai.then(|| ai.clone()),
            ));
        }
    }
    let mut by_region: BTreeMap<String, Vec<DiscoveredNode>> = BTreeMap::new();
    let mut seen_names = HashSet::new();
    let mut kept_proxies: Vec<Value> = Vec::new();

    for p in proxies {
        let Some(pm) = p.as_mapping() else { continue };
        let Some(nm) = pm.get(s_key("name")).and_then(Value::as_str) else {
            continue;
        };
        let nm = nm.trim();
        if nm.is_empty() || nm == "DIRECT" || nm == "REJECT" || !seen_names.insert(nm.to_string()) {
            continue;
        }
        kept_proxies.push(p.clone());
        if is_info_node(nm) {
            continue;
        }
        let (region, manual_group, mut auto_group, mut ai_group) = declared.remove(nm).unwrap_or_else(|| {
            let (r, m, a, ai) = classify_region_from_name(nm);
            (r.into(), m.into(), a.into(), ai.map(str::to_string))
        });
        let allows = |group: &str| limits.get(group).is_none_or(|members| members.contains(nm));
        if !allows(&manual_group) || !allows(&auto_group) {
            auto_group.clear();
        }
        ai_group = ai_group.filter(|ai| allows(&manual_group) && allows(ai));
        by_region.entry(region.clone()).or_default().push(DiscoveredNode {
            region, manual_group, auto_group, ai_group, name: nm.to_string(),
        });
    }

    let mut discovered: Vec<DiscoveredNode> = Vec::new();
    let mut manual_group_members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut all_probe_nodes: Vec<String> = Vec::new();

    for mut items in by_region.into_values() {
        if items.iter().any(|n| !n.name.contains("实验性")) {
            items.retain(|n| !n.name.contains("实验性"));
        }
        for node in items {
            manual_group_members.entry(node.manual_group.clone()).or_default().push(node.name.clone());
            all_probe_nodes.push(node.name.clone());
            discovered.push(node);
        }
    }

    if discovered.is_empty() {
        return Err("目标订阅未发现任何可测正式节点".into());
    }

    // 3. 组装极简沙盒配置（绝不设 port/redir/tproxy/tun/dns.listen，零端口冲突）
    let mut sb = Mapping::new();
    sb.insert(s_key("mode"), Value::String("rule".into()));
    sb.insert(s_key("allow-lan"), Value::Bool(false));
    sb.insert(s_key("ipv6"), Value::Bool(false));
    sb.insert(s_key("log-level"), Value::String("silent".into()));
    sb.insert(
        s_key("external-controller"),
        Value::String(format!("127.0.0.1:{ctrl_port}")),
    );
    sb.insert(s_key("secret"), Value::String(secret.to_string()));

    // 保留原订阅非 IP hosts 映射（供沙盒自身 DNS 解析）
    if let Some(hm) = hosts_map {
        if !hm.is_empty() {
            sb.insert(s_key("hosts"), Value::Mapping(hm.clone()));
        }
    }

    // 沙盒内 DNS（无 listen 端口，自动保留原订阅专用节点 DNS）
    let dedicated_dns = extract_dedicated_proxy_dns(root_map);
    let proxy_dns_vals: Vec<Value> = if !dedicated_dns.is_empty() {
        dedicated_dns.into_iter().map(Value::String).collect()
    } else {
        vec![
            Value::String("https://223.5.5.5/dns-query".into()),
            Value::String("https://doh.pub/dns-query".into()),
        ]
    };

    let mut dns_map = Mapping::new();
    dns_map.insert(s_key("enable"), Value::Bool(true));
    dns_map.insert(s_key("ipv6"), Value::Bool(false));
    dns_map.insert(s_key("enhanced-mode"), Value::String("redir-host".into()));
    dns_map.insert(
        s_key("default-nameserver"),
        Value::Sequence(vec![
            Value::String("223.5.5.5".into()),
            Value::String("119.29.29.29".into()),
        ]),
    );
    dns_map.insert(
        s_key("nameserver"),
        Value::Sequence(vec![
            Value::String("https://223.5.5.5/dns-query".into()),
            Value::String("https://doh.pub/dns-query".into()),
        ]),
    );
    dns_map.insert(
        s_key("proxy-server-nameserver"),
        Value::Sequence(proxy_dns_vals),
    );
    if let Some(orig_policy) = root_map
        .get(s_key("dns"))
        .and_then(Value::as_mapping)
        .and_then(|d| d.get(s_key("proxy-server-nameserver-policy")))
        .and_then(Value::as_mapping)
    {
        if !orig_policy.is_empty() {
            dns_map.insert(
                s_key("proxy-server-nameserver-policy"),
                Value::Mapping(orig_policy.clone()),
            );
        }
    }
    sb.insert(s_key("dns"), Value::Mapping(dns_map));

    // 4 路仅回环隔离探测 listeners
    let mut listeners: Vec<Value> = Vec::new();
    for (idx, &port) in probe_ports.iter().enumerate() {
        let mut lm = Mapping::new();
        lm.insert(s_key("name"), Value::String(probe_listener_name(idx)));
        lm.insert(s_key("type"), Value::String("http".into()));
        lm.insert(s_key("port"), Value::Number(port.into()));
        lm.insert(s_key("listen"), Value::String("127.0.0.1".into()));
        lm.insert(s_key("proxy"), Value::String(probe_group_name(idx)));
        listeners.push(Value::Mapping(lm));
    }
    sb.insert(s_key("listeners"), Value::Sequence(listeners));

    sb.insert(s_key("proxies"), Value::Sequence(kept_proxies));

    // 地区手动组 + 探测槽选择组
    let mut groups: Vec<Value> = Vec::new();
    for (mg_name, members) in manual_group_members {
        let mut gm = Mapping::new();
        gm.insert(s_key("name"), Value::String(mg_name));
        gm.insert(s_key("type"), Value::String("select".into()));
        gm.insert(
            s_key("proxies"),
            Value::Sequence(members.into_iter().map(Value::String).collect()),
        );
        groups.push(Value::Mapping(gm));
    }

    let mut probe_members: Vec<Value> = all_probe_nodes.into_iter().map(Value::String).collect();
    probe_members.push(Value::String("DIRECT".into()));
    for idx in 0..probe_ports.len() {
        let mut gm = Mapping::new();
        gm.insert(s_key("name"), Value::String(probe_group_name(idx)));
        gm.insert(s_key("type"), Value::String("select".into()));
        gm.insert(s_key("hidden"), Value::Bool(true));
        gm.insert(s_key("proxies"), Value::Sequence(probe_members.clone()));
        groups.push(Value::Mapping(gm));
    }
    sb.insert(s_key("proxy-groups"), Value::Sequence(groups));
    sb.insert(
        s_key("rules"),
        Value::Sequence(vec![Value::String("MATCH,DIRECT".into())]),
    );

    let dumped =
        serde_yaml::to_string(&Value::Mapping(sb)).map_err(|e| format!("序列化沙盒 YAML 失败: {e}"))?;
    let safe_yaml = quote_yaml11_ambiguous_scalars(&dumped);
    Ok((safe_yaml, discovered))
}

fn find_core_binary() -> Result<PathBuf, String> {
    if let Some(env_bin) = std::env::var_os("NODE_QUALITY_CORE_BIN") {
        let p = PathBuf::from(env_bin);
        if p.is_file() {
            return Ok(p);
        }
    }
    for cand in [
        "/etc/openclash/core/clash_meta",
        "/etc/openclash/core/clash",
        "/usr/bin/mihomo",
        "/usr/bin/clash",
    ] {
        let p = Path::new(cand);
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
    }
    Err("未找到 Mihomo / Clash 内核二进制（/etc/openclash/core/clash_meta）".into())
}

#[cfg(unix)]
fn detect_bypass_gid() -> u32 {
    if let Some(pid) = clash_pid() {
        let first_pid = pid.split_whitespace().next().unwrap_or("");
        if !first_pid.is_empty() {
            if let Ok(status) = fs::read_to_string(format!("/proc/{first_pid}/status")) {
                for line in status.lines() {
                    if let Some(rest) = line.strip_prefix("Gid:") {
                        if let Some(gid_str) = rest.split_whitespace().next() {
                            if let Ok(gid) = gid_str.parse::<u32>() {
                                return gid;
                            }
                        }
                    }
                }
            }
        }
    }
    65534 // OpenClash 默认绕过 GID (nogroup)
}

fn allocate_loopback_ports(count: usize) -> Result<Vec<u16>, String> {
    let mut listeners = Vec::with_capacity(count);
    let mut ports = Vec::with_capacity(count);
    for _ in 0..count {
        let l = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("申请临时回环端口失败: {e}"))?;
        let port = l
            .local_addr()
            .map_err(|e| format!("读取临时端口失败: {e}"))?
            .port();
        ports.push(port);
        listeners.push(l);
    }
    drop(listeners);
    Ok(ports)
}

fn generate_ephemeral_secret() -> String {
    let mut hasher = Sha256::new();
    let mut rand_buf = [0u8; 32];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut rand_buf).is_ok() {
            hasher.update(rand_buf);
        }
    }
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(now_unix().to_le_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for b in digest.iter().take(16) {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

pub struct SandboxInstance {
    child: Child,
    tmp_dir: PathBuf,
}

impl SandboxInstance {
    pub fn start(
        paths: &Paths,
        profile: &str,
        config_file: &Path,
        slot_count: usize,
    ) -> Result<(Self, MihomoClient, Vec<DiscoveredNode>, Vec<ProbeSlot>), String> {
        let core_bin = find_core_binary()?;
        let raw_yaml = fs::read_to_string(config_file)
            .map_err(|e| format!("读取订阅配置失败 ({}): {e}", config_file.display()))?;

        let slots_n = slot_count.clamp(1, PROBE_SLOTS);
        let ports = allocate_loopback_ports(1 + slots_n)?;
        let ctrl_port = ports[0];
        let probe_ports = &ports[1..];
        let secret = generate_ephemeral_secret();

        let (sandbox_yaml, discovered) =
            prepare_sandbox_yaml(&raw_yaml, ctrl_port, &secret, probe_ports)?;

        let tmp_dir = PathBuf::from(format!(
            "/tmp/nq-sandbox-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&tmp_dir)
            .map_err(|e| format!("创建沙盒临时目录失败 ({}): {e}", tmp_dir.display()))?;
        #[cfg(unix)]
        let _ = fs::set_permissions(&tmp_dir, fs::Permissions::from_mode(0o700));

        let cfg_path = tmp_dir.join("config.yaml");
        {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&cfg_path)
                .map_err(|e| {
                    let _ = fs::remove_dir_all(&tmp_dir);
                    format!("写入沙盒配置失败: {e}")
                })?;
            f.write_all(sandbox_yaml.as_bytes()).map_err(|e| {
                let _ = fs::remove_dir_all(&tmp_dir);
                format!("写入沙盒配置内容失败: {e}")
            })?;
            #[cfg(unix)]
            let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        }

        // 完全独立工作目录，避免与主 OpenClash 争抢 /etc/openclash/cache.db 文件锁；
        // 对已存在的 GeoDB 文件建立只读符号链接，避免内核因缺少数据库而触发联网下载。
        #[cfg(unix)]
        for geodb in ["Country.mmdb", "GeoIP.dat", "GeoSite.dat", "geoip.metadb"] {
            let src = Path::new("/etc/openclash").join(geodb);
            if src.is_file() {
                let _ = std::os::unix::fs::symlink(&src, tmp_dir.join(geodb));
            }
        }

        let log_path = tmp_dir.join("core.log");
        let log_out = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .map_err(|e| {
                let _ = fs::remove_dir_all(&tmp_dir);
                format!("创建沙盒日志失败: {e}")
            })?;
        let log_err = log_out.try_clone().map_err(|e| {
            let _ = fs::remove_dir_all(&tmp_dir);
            format!("克隆沙盒日志句柄失败: {e}")
        })?;

        let mut cmd = Command::new(&core_bin);
        cmd.args([
            "-d",
            &tmp_dir.to_string_lossy(),
            "-f",
            &cfg_path.to_string_lossy(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));

        // 继承主 OpenClash 的绕过 GID（默认 65534），避免沙盒出站流量被主透明代理套娃
        #[cfg(unix)]
        {
            let bypass_gid = detect_bypass_gid();
            cmd.gid(bypass_gid);
        }

        let child = cmd.spawn().map_err(|e| {
            let _ = fs::remove_dir_all(&tmp_dir);
            format!("启动沙盒内核失败 ({}): {e}", core_bin.display())
        })?;

        let mut inst = Self { child, tmp_dir };
        let client = MihomoClient::from_endpoint(
            format!("http://127.0.0.1:{ctrl_port}"),
            secret,
            profile.to_string(),
            None,
        );

        // 等待沙盒控制器与回环探测口就绪（最多 10 秒）
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(Some(exited)) = inst.child.try_wait() {
                let tail = fs::read_to_string(&log_path)
                    .unwrap_or_default()
                    .lines()
                    .rev()
                    .take(6)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ");
                return Err(format!(
                    "沙盒内核异常退出 ({exited}): {}",
                    if tail.is_empty() { "无输出".into() } else { tail }
                ));
            }
            if client.check_controller().is_ok()
                && probe_ports.iter().all(|&p| is_loopback_port_open(p))
            {
                break;
            }
            if Instant::now() >= deadline {
                return Err("等待沙盒内核控制器就绪超时 (10s)".into());
            }
            thread::sleep(Duration::from_millis(120));
        }

        let _ = paths;
        let slots: Vec<ProbeSlot> = probe_ports
            .iter()
            .enumerate()
            .map(|(idx, &port)| ProbeSlot {
                group_name: probe_group_name(idx),
                port,
            })
            .collect();

        Ok((inst, client, discovered, slots))
    }
}

impl Drop for SandboxInstance {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.tmp_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_profile_name_rejects_traversal_and_shell_chars() {
        assert!(validate_profile_name("花云").is_ok());
        assert!(validate_profile_name("my-sub_01").is_ok());
        assert!(validate_profile_name("").is_err());
        assert!(validate_profile_name("../etc/passwd").is_err());
        assert!(validate_profile_name("a/b").is_err());
        assert!(validate_profile_name("a\\b").is_err());
        assert!(validate_profile_name(".hidden").is_err());
        assert!(validate_profile_name("bad\nname").is_err());
    }

    #[test]
    fn classify_regions_and_other_fallback() {
        assert_eq!(classify_region_from_name("🇭🇰 香港 01").0, "香港");
        assert_eq!(classify_region_from_name("JP Tokyo IEPL").0, "日本");
        assert_eq!(classify_region_from_name("SG 狮城专线").0, "新加坡");
        assert_eq!(classify_region_from_name("US Los Angeles").0, "美国");
        assert_eq!(classify_region_from_name("TW 台北 02").0, "台湾");
        assert_eq!(classify_region_from_name("越南胡志明 01").0, "越南");
        assert_eq!(classify_region_from_name("🇹🇭 泰国曼谷自建").0, OTHER_REGION);
        assert_eq!(classify_region_from_name("🇬🇧 英国伦敦").0, OTHER_REGION);
    }

    #[test]
    fn prepare_sandbox_yaml_expands_hosts_keeps_dedicated_dns_and_is_loopback_only() {
        let raw = r#"
hosts:
  alias.example.com: real.example.net
dns:
  proxy-server-nameserver:
    - https://223.5.5.5/dns-query
    - https://private-dns.example.org:8443/dns-query
proxies:
  - name: "剩余流量：100 GB"
    type: ss
    server: 1.2.3.4
    port: 443
  - name: "🇯🇵 日本节点 1"
    type: ss
    server: alias.example.com
    port: 443
    cipher: aes-128-gcm
    password: secret
  - name: "🇯🇵 日本实验性 1"
    type: ss
    server: 2.3.4.5
    port: 443
    cipher: aes-128-gcm
    password: secret
  - name: "🇹🇭 泰国自建 1"
    type: trojan
    server: 3.4.5.6
    port: 443
    password: secret
"#;
        let (yaml_out, nodes) =
            prepare_sandbox_yaml(raw, 40000, "testsecret", &[40001, 40002]).unwrap();
        // 信息节点与混合区实验性节点应被过滤，保留日本正式节点 + 泰国归入其他
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().any(|n| n.name == "🇯🇵 日本节点 1" && n.region == "日本"));
        assert!(nodes.iter().any(|n| n.name == "🇹🇭 泰国自建 1" && n.region == OTHER_REGION && n.auto_group.is_empty()));

        let parsed: Value = serde_yaml::from_str(&yaml_out).unwrap();
        let m = parsed.as_mapping().unwrap();
        assert_eq!(
            m.get(s_key("external-controller")).and_then(Value::as_str),
            Some("127.0.0.1:40000")
        );
        assert_eq!(m.get(s_key("allow-lan")).and_then(Value::as_bool), Some(false));
        assert!(m.get(s_key("port")).is_none());
        assert!(m.get(s_key("redir-port")).is_none());
        assert!(m.get(s_key("tproxy-port")).is_none());
        assert!(m.get(s_key("tun")).is_none());

        // hosts 别名已展开
        let proxies = m.get(s_key("proxies")).and_then(Value::as_sequence).unwrap();
        let jp = proxies
            .iter()
            .find(|p| p.as_mapping().and_then(|pm| pm.get(s_key("name"))).and_then(Value::as_str) == Some("🇯🇵 日本节点 1"))
            .unwrap();
        assert_eq!(
            jp.as_mapping().unwrap().get(s_key("server")).and_then(Value::as_str),
            Some("real.example.net")
        );

        // 专用节点 DNS 已保留
        let pdns = m
            .get(s_key("dns"))
            .and_then(Value::as_mapping)
            .unwrap()
            .get(s_key("proxy-server-nameserver"))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(pdns.len(), 1);
        assert_eq!(pdns[0].as_str(), Some("https://private-dns.example.org:8443/dns-query"));
    }

    #[test]
    fn discover_available_profiles_lists_active_first_and_ignores_hidden() {
        let tmp = std::env::temp_dir().join(format!("nq_prof_disc_{}_{}", std::process::id(), now_unix()));
        let oc_dir = tmp.join("oc_cfg");
        fs::create_dir_all(&oc_dir).unwrap();
        fs::write(oc_dir.join("beta.yaml"), "proxies: []\n").unwrap();
        fs::write(oc_dir.join("alpha.yml"), "proxies: []\n").unwrap();
        fs::write(oc_dir.join(".hidden.yaml"), "proxies: []\n").unwrap();
        fs::write(oc_dir.join("empty.yaml"), "").unwrap();
        fs::write(oc_dir.join("readme.txt"), "hi").unwrap();

        let paths = Paths {
            base_dir: tmp.join("nq"),
            log_file: tmp.join("nq.log"),
            lock_dir: tmp.join("nq.lock"),
            state_file: tmp.join("nq.state"),
            oc_config_dir: oc_dir,
        };
        let list = discover_available_profiles(&paths, "beta");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "beta");
        assert!(list[0].is_active);
        assert_eq!(list[1].name, "alpha");
        assert!(!list[1].is_active);
        let _ = fs::remove_dir_all(&tmp);
    }
}
