use crate::config::{atomic_write, load_config, Paths, RegionStrategy, PROBE_BASE_PORT, PROBE_SLOTS};
use crate::model::{quality_tier_region, OrderDocument, AI_GROUPS, REGION_AUTO_GROUPS};
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const PROBE_LISTENER_PREFIX: &str = "node-quality-probe";
pub const PROBE_GROUP_PREFIX: &str = "质量检测";

pub fn probe_listener_name(slot_idx: usize) -> String {
    format!("{PROBE_LISTENER_PREFIX}-{}", slot_idx + 1)
}

pub fn probe_group_name(slot_idx: usize) -> String {
    format!("{PROBE_GROUP_PREFIX}-{}", slot_idx + 1)
}

pub fn probe_slot_port(slot_idx: usize) -> u16 {
    PROBE_BASE_PORT + (slot_idx as u16)
}

fn s_key(k: &str) -> Value {
    Value::String(k.to_string())
}

fn str_val<'a>(m: &'a Mapping, k: &str) -> Option<&'a str> {
    m.get(s_key(k)).and_then(Value::as_str)
}

fn strip_yaml_ext(name: &str) -> String {
    if let Some(s) = name.strip_suffix(".yaml") {
        s.to_string()
    } else if let Some(s) = name.strip_suffix(".yml") {
        s.to_string()
    } else if let Some(s) = name.strip_suffix(".YAML") {
        s.to_string()
    } else if let Some(s) = name.strip_suffix(".YML") {
        s.to_string()
    } else {
        name.to_string()
    }
}

pub fn resolve_profile_name(
    config_path: &Path,
    explicit_profile: Option<&str>,
    paths: &Paths,
) -> String {
    if let Some(p) = explicit_profile.filter(|s| !s.is_empty()) {
        return strip_yaml_ext(p);
    }
    let base = config_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(strip_yaml_ext)
        .unwrap_or_default();
    if !base.is_empty() && paths.order_file(&base).is_file() {
        return base;
    }
    if let Ok(out) = std::process::Command::new("uci")
        .args(["-q", "get", "openclash.config.config_path"])
        .output()
    {
        if out.status.success() {
            let uci_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !uci_str.is_empty() {
                if let Some(fname) = Path::new(&uci_str).file_name().and_then(|s| s.to_str()) {
                    return strip_yaml_ext(fname);
                }
            }
        }
    }
    base
}

pub fn load_order(paths: &Paths, profile_name: &str) -> Option<OrderDocument> {
    if profile_name.is_empty() {
        return None;
    }
    let p = paths.order_file(profile_name);
    let meta = fs::symlink_metadata(&p).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let raw = fs::read_to_string(&p).ok()?;
    serde_json::from_str::<OrderDocument>(&raw).ok().filter(|doc| doc.profile == profile_name)
}

// Recover the leaf lists from the YAML itself before removing any generated
// group. A report can be missing, stale, or belong to another profile.
pub(crate) fn expand_quality_tiers(
    groups: &mut Vec<Value>,
    leaf_names: &HashSet<String>,
) -> Result<(), String> {
    let mut tiers = HashMap::new();
    for g in groups.iter().filter_map(Value::as_mapping) {
        let Some(name) = str_val(g, "name") else { continue };
        if quality_tier_region(name).is_some()
            && str_val(g, "type") == Some("url-test")
            && g.get("hidden").and_then(Value::as_bool) == Some(true)
            && str_val(g, "empty-fallback") == Some("REJECT")
        {
            if let Some(nodes) = g.get("proxies").and_then(Value::as_sequence) {
                tiers.insert(name.to_string(), nodes.clone());
            }
        }
    }
    if tiers.is_empty() {
        return Ok(());
    }

    let mut used = HashSet::new();
    for gm in groups.iter_mut().filter_map(Value::as_mapping_mut) {
        let Some(region) = str_val(gm, "name").and_then(|n| n.strip_suffix("-自动")) else {
            continue;
        };
        if str_val(gm, "type") != Some("fallback") {
            continue;
        }
        let Some(list) = gm.get("proxies").and_then(Value::as_sequence) else { continue };
        let mut flat = Vec::new();
        let mut expanded = false;
        for item in list {
            if let Some(key) = item.as_str().filter(|n| quality_tier_region(n) == Some(region)) {
                if let Some(members) = tiers.get(key) {
                    if members.is_empty() {
                        return Err(format!("质量分组 {key} 为空，保留原配置"));
                    }
                    used.insert(key.to_string());
                    flat.extend_from_slice(members);
                    expanded = true;
                    continue;
                }
            }
            flat.push(item.clone());
        }
        if expanded {
            gm.insert(s_key("proxies"), Value::Sequence(flat));
            restore_flat_url_test(gm, leaf_names);
        }
    }
    // Never remove a helper still used by another policy.
    for group in groups.iter() {
        if let Some(seq) = group.get("proxies").and_then(Value::as_sequence) {
            for key in seq.iter().filter_map(Value::as_str) {
                if used.contains(key) {
                    return Err(format!("质量分组 {key} 仍被其他策略引用，保留原配置"));
                }
            }
        }
    }
    groups.retain(|g| !g.get("name").and_then(Value::as_str).is_some_and(|n| used.contains(n)));
    Ok(())
}

fn restore_flat_url_test(gm: &mut Mapping, leaf_names: &HashSet<String>) {
    let flat = gm.get("proxies").and_then(Value::as_sequence).is_some_and(|list| {
        list.iter().all(|v| v.as_str().is_some_and(|n| leaf_names.contains(n)))
    });
    // A mixed failover chain must never turn into a race against its backup.
    if flat && str_val(gm, "type") == Some("fallback") && gm.get("include-all").is_none()
        && !gm.contains_key("use")
    {
        gm.insert(s_key("type"), Value::String("url-test".into()));
        gm.insert(s_key("tolerance"), Value::Number(80.into()));
        gm.insert(s_key("lazy"), Value::Bool(true));
        gm.insert(s_key("max-failed-times"), Value::Number(2.into()));
    }
}

// A stale report can rank existing members, never add a removed node or drop
// an untested new one. The latter stay at the tail in declaration order.
fn append_unranked(
    group: &Mapping,
    seen: &HashSet<String>,
    allowed: &HashSet<String>,
    output: &mut Vec<Value>,
) {
    if let Some(declared) = group.get("proxies").and_then(Value::as_sequence) {
        output.extend(declared.iter().filter(|v| {
            v.as_str().is_some_and(|n| allowed.contains(n) && !seen.contains(n))
        }).cloned());
    }
}

pub fn apply_quality_value(
    root: &mut Value,
    order: Option<&OrderDocument>,
    enabled: bool,
    region_strategy: RegionStrategy,
) -> Result<bool, String> {
    apply_quality_with_tails(root, order, enabled, region_strategy, &HashSet::new())
}

// The normal overwrite hook runs before secondary policies are appended.
// A live document can already contain them. In that case even a single
// purity tier must remain ahead of, and never race, the secondary chain.
pub(crate) fn apply_quality_with_tails(
    root: &mut Value,
    order: Option<&OrderDocument>,
    enabled: bool,
    region_strategy: RegionStrategy,
    with_tail: &HashSet<&str>,
) -> Result<bool, String> {
    let root_map = root
        .as_mapping_mut()
        .ok_or_else(|| "YAML 根节点必须是对象映射".to_string())?;

    if !root_map
        .get(s_key("proxy-groups"))
        .is_some_and(Value::is_sequence)
    {
        return Ok(false);
    }

    // 1. 幂等注入 4 路仅回环 127.0.0.1:17896..17899 隔离探测入站
    let mut listeners: Vec<Value> = root_map
        .get(s_key("listeners"))
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|l| {
            l.as_mapping()
                .and_then(|m| str_val(m, "name"))
                .is_none_or(|nm| {
                    nm != PROBE_LISTENER_PREFIX && !nm.starts_with(&format!("{PROBE_LISTENER_PREFIX}-"))
                })
        })
        .collect();

    for slot in 0..PROBE_SLOTS {
        let mut lm = Mapping::new();
        lm.insert(s_key("name"), Value::String(probe_listener_name(slot)));
        lm.insert(s_key("type"), Value::String("http".into()));
        lm.insert(s_key("port"), Value::Number(probe_slot_port(slot).into()));
        lm.insert(s_key("listen"), Value::String("127.0.0.1".into()));
        lm.insert(s_key("proxy"), Value::String(probe_group_name(slot)));
        listeners.push(Value::Mapping(lm));
    }
    root_map.insert(s_key("listeners"), Value::Sequence(listeners));

    // 2. 收集真实节点名集合
    let mut node_set: HashSet<String> = HashSet::new();
    if let Some(proxies) = root_map.get(s_key("proxies")).and_then(Value::as_sequence) {
        for p in proxies {
            if let Some(nm) = p.as_mapping().and_then(|m| str_val(m, "name")) {
                if !nm.is_empty() {
                    node_set.insert(nm.to_string());
                }
            }
        }
    }

    // 3. 清除旧内部隐藏组保证双遍幂等
    let mut orig_groups = root_map
        .get(s_key("proxy-groups"))
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    expand_quality_tiers(&mut orig_groups, &node_set)?;
    let mut groups: Vec<Value> = orig_groups
        .into_iter()
        .filter(|g| {
            g.as_mapping()
                .and_then(|m| str_val(m, "name"))
                .is_none_or(|nm| {
                    nm != PROBE_GROUP_PREFIX
                        && !nm.starts_with(&format!("{PROBE_GROUP_PREFIX}-"))
                })
        })
        .collect();

    let mut existing_names: HashSet<String> = groups.iter()
        .filter_map(|g| g.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut extra_groups: Vec<Value> = Vec::new();
    let managed_region = |name: &str| REGION_AUTO_GROUPS.contains(&name)
        || (name.ends_with("-自动") && !name.ends_with("-AI-自动")
            && order.is_some_and(|o| o.region_orders.contains_key(name) || o.regions.contains_key(name)));

    let has_providers = root_map.get("proxy-providers").and_then(Value::as_mapping)
        .is_some_and(|p| !p.is_empty());
    if enabled {
        for g in &mut groups {
            let Some(gm) = g.as_mapping_mut() else {
                continue;
            };
            let gname = str_val(gm, "name").unwrap_or("").to_string();

            let ai = AI_GROUPS.contains(&gname.as_str())
                || (gname.ends_with("-AI-自动") && order.is_some_and(|o| o.ai.contains_key(&gname)));
            if !matches!(str_val(gm, "type"), Some("url-test" | "fallback"))
                || (!ai && !managed_region(&gname))
            {
                continue;
            }
            // A nested policy may carry a separate backup chain or manual choice.
            if gm.get("proxies").and_then(Value::as_sequence).is_some_and(|seq| {
                seq.iter().any(|v| !v.as_str().is_some_and(|n| node_set.contains(n)))
            }) {
                continue;
            }
            let Some(allowed) = crate::membership::allowed(gm, &node_set, has_providers) else {
                continue;
            };
            let node_set = &allowed;
            if ai {
                gm.insert(s_key("type"), Value::String("fallback".into()));
                gm.remove(s_key("tolerance"));
                gm.insert(s_key("lazy"), Value::Bool(true));
                gm.insert(s_key("max-failed-times"), Value::Number(2.into()));

                if let Some(cand) = order.and_then(|o| o.ai.get(&gname)) {
                    let mut seen = HashSet::new();
                    let mut valid: Vec<Value> = cand
                        .iter()
                        .filter(|n| node_set.contains(*n) && seen.insert((*n).clone()))
                        .map(|n| Value::String(n.clone()))
                        .collect();
                    if !valid.is_empty() {
                        append_unranked(gm, &seen, node_set, &mut valid);
                        gm.insert(s_key("proxies"), Value::Sequence(valid));
                        gm.remove(s_key("include-all"));
                        gm.remove(s_key("include-all-proxies"));
                        gm.remove(s_key("filter"));
                    }
                }
            } else {
                if region_strategy == RegionStrategy::LatencyFirst {
                    restore_flat_url_test(gm, node_set);
                    continue;
                }
                if region_strategy == RegionStrategy::WeightedFallback {
                    let mut seen = HashSet::new();
                    let mut valid: Vec<Value> = Vec::new();
                    if let Some(ordered) = order.and_then(|o| o.region_orders.get(&gname)) {
                        for n in ordered {
                            if node_set.contains(n) && seen.insert(n.clone()) {
                                valid.push(Value::String(n.clone()));
                            }
                        }
                    }
                    // 平滑兼容：刚升级 v1.4.0 且尚未重新巡检时，旧 order 文件若仅有 regions 也可先展开
                    if valid.is_empty() {
                        if let Some(tiers_raw) = order.and_then(|o| o.regions.get(&gname)) {
                            for td in tiers_raw {
                                for n in &td.nodes {
                                    if node_set.contains(n) && seen.insert(n.clone()) {
                                        valid.push(Value::String(n.clone()));
                                    }
                                }
                            }
                        }
                    }
                    if !valid.is_empty() {
                        append_unranked(gm, &seen, node_set, &mut valid);
                        gm.insert(s_key("type"), Value::String("fallback".into()));
                        gm.remove(s_key("tolerance"));
                        gm.remove(s_key("include-all"));
                        gm.remove(s_key("include-all-proxies"));
                        gm.remove(s_key("filter"));
                        gm.insert(s_key("lazy"), Value::Bool(true));
                        gm.insert(s_key("max-failed-times"), Value::Number(2.into()));
                        gm.insert(s_key("proxies"), Value::Sequence(valid));
                    } else {
                        restore_flat_url_test(gm, node_set);
                    }
                    continue;
                }
                let mut applied_tiered = false;
                if let Some(tiers_raw) = order.and_then(|o| o.regions.get(&gname)) {
                    let mut active_tiers: Vec<(String, Vec<String>)> = Vec::new();
                    let mut seen = HashSet::new();
                    for td in tiers_raw {
                        let tnodes: Vec<String> = td
                            .nodes
                            .iter()
                            .filter(|n| node_set.contains(*n) && seen.insert((*n).clone()))
                            .cloned()
                            .collect();
                        if !td.tier.is_empty() && !tnodes.is_empty() {
                            active_tiers.push((td.tier.clone(), tnodes));
                        }
                    }

                    if active_tiers.len() >= 2
                        || (active_tiers.len() == 1 && with_tail.contains(gname.as_str()))
                    {
                        let prefix = gname.strip_suffix("-自动").unwrap_or(&gname);
                        let interval = gm
                            .get(s_key("interval"))
                            .cloned()
                            .unwrap_or_else(|| Value::Number(300.into()));
                        let url = gm.get(s_key("url")).cloned().unwrap_or_else(|| {
                            Value::String("https://www.gstatic.com/generate_204".into())
                        });
                        let expected = gm
                            .get(s_key("expected-status"))
                            .cloned()
                            .unwrap_or_else(|| Value::Number(204.into()));
                        let timeout = gm
                            .get(s_key("timeout"))
                            .cloned()
                            .unwrap_or_else(|| Value::Number(10000.into()));

                        let mut chain: Vec<Value> = Vec::new();
                        for (tlabel, tnodes) in active_tiers {
                            if tnodes.len() == 1 {
                                chain.push(Value::String(tnodes[0].clone()));
                            } else {
                                let sub_name = format!("{prefix}-质量-{tlabel}");
                                if !existing_names.insert(sub_name.clone()) {
                                    return Err(format!("策略组 {sub_name} 已存在，保留原配置"));
                                }
                                let mut sub = Mapping::new();
                                sub.insert(s_key("name"), Value::String(sub_name.clone()));
                                sub.insert(s_key("type"), Value::String("url-test".into()));
                                sub.insert(s_key("interval"), interval.clone());
                                sub.insert(s_key("tolerance"), Value::Number(80.into()));
                                sub.insert(s_key("url"), url.clone());
                                sub.insert(s_key("expected-status"), expected.clone());
                                sub.insert(s_key("timeout"), timeout.clone());
                                sub.insert(s_key("lazy"), Value::Bool(true));
                                sub.insert(s_key("hidden"), Value::Bool(true));
                                for key in ["exclude-filter", "exclude-type"] {
                                    if let Some(value) = gm.get(key) {
                                        sub.insert(s_key(key), value.clone());
                                    }
                                }
                                sub.insert(s_key("max-failed-times"), Value::Number(2.into()));
                                sub.insert(
                                    s_key("empty-fallback"),
                                    Value::String("REJECT".into()),
                                );
                                sub.insert(
                                    s_key("proxies"),
                                    Value::Sequence(
                                        tnodes.into_iter().map(Value::String).collect(),
                                    ),
                                );
                                extra_groups.push(Value::Mapping(sub));
                                chain.push(Value::String(sub_name));
                            }
                        }
                        append_unranked(gm, &seen, node_set, &mut chain);

                        gm.insert(s_key("type"), Value::String("fallback".into()));
                        gm.remove(s_key("tolerance"));
                        gm.remove(s_key("include-all"));
                        gm.remove(s_key("include-all-proxies"));
                        gm.remove(s_key("filter"));
                        gm.insert(s_key("lazy"), Value::Bool(true));
                        gm.insert(s_key("max-failed-times"), Value::Number(2.into()));
                        gm.insert(s_key("proxies"), Value::Sequence(chain));
                        applied_tiered = true;
                    }
                }
                if !applied_tiered {
                    restore_flat_url_test(gm, node_set);
                }
            }
        }
    } else {
        for g in &mut groups {
            if let Some(gm) = g.as_mapping_mut() {
                let gname = str_val(gm, "name").unwrap_or("").to_string();
                if managed_region(&gname) && matches!(str_val(gm, "type"), Some("url-test" | "fallback")) {
                    restore_flat_url_test(gm, &node_set);
                }
            }
        }
    }

    groups.extend(extra_groups);

    // 4. 注入 4 个隐藏隔离探测选择组（界面不可见）
    for slot in 0..PROBE_SLOTS {
        let mut pg = Mapping::new();
        pg.insert(s_key("name"), Value::String(probe_group_name(slot)));
        pg.insert(s_key("type"), Value::String("select".into()));
        pg.insert(s_key("include-all"), Value::Bool(true));
        pg.insert(s_key("hidden"), Value::Bool(true));
        pg.insert(s_key("empty-fallback"), Value::String("REJECT".into()));
        groups.push(Value::Mapping(pg));
    }

    root_map.insert(s_key("proxy-groups"), Value::Sequence(groups));
    Ok(true)
}

fn is_yaml11_bool_word(s: &str) -> bool {
    matches!(
        s,
        "y" | "Y"
            | "yes"
            | "Yes"
            | "YES"
            | "n"
            | "N"
            | "no"
            | "No"
            | "NO"
            | "on"
            | "On"
            | "ON"
            | "off"
            | "Off"
            | "OFF"
    )
}

/// OpenClash 后续阶段会用 Ruby Psych (YAML 1.1) 重新解析并写出配置。
/// serde_yaml 按 YAML 1.2 规范不对 off/on/yes/no/y/n 加引号，会被 YAML 1.1 误转为布尔值
/// （例如 find-process-mode: off -> false 导致 Mihomo 报 invalid find process mode）。
/// 此函数为所有裸 YAML 1.1 布尔词值自动补齐单引号，同时保留标准 true/false 布尔值不变。
pub fn quote_yaml11_ambiguous_scalars(yaml: &str) -> String {
    let mut out = String::with_capacity(yaml.len() + 64);
    for line in yaml.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        let mut rewritten = None;

        // 情形 1: 序列项 "  - off"
        let trimmed_start = body.trim_start_matches(' ');
        let indent_len = body.len() - trimmed_start.len();
        if let Some(after_dash) = trimmed_start.strip_prefix("- ") {
            let val = after_dash.trim_end();
            if is_yaml11_bool_word(val) {
                rewritten = Some(format!("{}- '{}'", &body[..indent_len], val));
            }
        } else if let Some(colon_pos) = body.find(": ") {
            // 情形 2: 键值 "find-process-mode: off"
            let val = body[colon_pos + 2..].trim_end();
            if is_yaml11_bool_word(val) {
                rewritten = Some(format!("{}: '{}'", &body[..colon_pos], val));
            }
        }

        if let Some(rw) = rewritten {
            out.push_str(&rw);
        } else {
            out.push_str(body);
        }
        out.push_str(nl);
    }
    out
}

pub fn run_hook(
    config_file: &Path,
    explicit_profile: Option<&str>,
    paths: &Paths,
) -> Result<(), String> {
    let meta = fs::symlink_metadata(config_file)
        .map_err(|e| format!("无法访问配置文件 ({}): {e}", config_file.display()))?;
    if !meta.file_type().is_file() {
        return Err("目标配置必须是普通文件（拒绝符号链接）".into());
    }
    let cfg = load_config(paths).unwrap_or_default();
    let profile_name = resolve_profile_name(config_file, explicit_profile, paths);
    let order = load_order(paths, &profile_name);

    let raw = fs::read_to_string(config_file)
        .map_err(|e| format!("读取 YAML 失败: {e}"))?;
    let mut val: Value =
        serde_yaml::from_str(&raw).map_err(|e| format!("解析 YAML 失败: {e}"))?;

    if apply_quality_value(&mut val, order.as_ref(), cfg.enabled, cfg.region_strategy)? {
        let dumped = serde_yaml::to_string(&val).map_err(|e| format!("写出 YAML 失败: {e}"))?;
        let safe_yaml = quote_yaml11_ambiguous_scalars(&dumped);
        atomic_write(config_file, safe_yaml.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AiFp, OrderFingerprint, OrderStats, TierGroup};
    use std::collections::BTreeMap;

    #[test]
    fn hook_is_strictly_idempotent_and_builds_hidden_tier_subgroups() {
        let yaml_src = r#"
proxies:
  - { name: "SG-Home", type: ss, server: a.example, port: 443 }
  - { name: "SG-DC-1", type: ss, server: b.example, port: 443 }
  - { name: "SG-DC-2", type: ss, server: c.example, port: 443 }
  - { name: "US-Biz-1", type: ss, server: d.example, port: 443 }
proxy-groups:
  - name: "新加坡-自动"
    type: url-test
    tolerance: 80
    include-all: true
    filter: "SG"
  - name: "美国-AI-自动"
    type: url-test
    tolerance: 100
    include-all: true
    filter: "US"
"#;
        let mut regions = BTreeMap::new();
        regions.insert(
            "新加坡-自动".into(),
            vec![
                TierGroup { tier: "T1".into(), rank: 1, nodes: vec!["SG-Home".into()] },
                TierGroup { tier: "T4c".into(), rank: 6, nodes: vec!["SG-DC-1".into(), "SG-DC-2".into()] },
            ],
        );
        let mut ai = BTreeMap::new();
        ai.insert("美国-AI-自动".into(), vec!["US-Biz-1".into()]);

        let order = OrderDocument {
            profile: "test".into(),
            updated_at: "2026-12-08 00:00:00".into(),
            region_strategy: "purity_first".into(),
            ai_strategy: "purity_balanced".into(),
            stats: OrderStats { total: 4, valid_quality: 4, elapsed_ms: 10, cache_hits: 0, queried: 4, api_fail: 0, ..Default::default() },
            fingerprint: OrderFingerprint {
                region_strategy: "purity_first".into(),
                ai_strategy: "purity_balanced".into(),
                region_first: BTreeMap::new(),
                regions: BTreeMap::new(),
                ai: BTreeMap::from([("美国-AI-自动".into(), AiFp { first: Some("US-Biz-1".into()), tiers: vec![] })]),
            },
            ai,
            regions,
            region_orders: BTreeMap::from([(
                "新加坡-自动".into(),
                vec!["SG-DC-1".into(), "SG-Home".into(), "SG-DC-2".into()],
            )]),
            summary: vec![],
            history: BTreeMap::new(),
        };

        let mut v1: Value = serde_yaml::from_str(yaml_src).unwrap();
        apply_quality_value(&mut v1, Some(&order), true, RegionStrategy::PurityFirst).unwrap();
        let dump1 = serde_yaml::to_string(&v1).unwrap();

        let mut v2: Value = serde_yaml::from_str(&dump1).unwrap();
        apply_quality_value(&mut v2, Some(&order), true, RegionStrategy::PurityFirst).unwrap();
        let dump2 = serde_yaml::to_string(&v2).unwrap();

        assert_eq!(dump1, dump2, "hook must be idempotent across double application");
        assert!(dump1.contains("新加坡-质量-T4c"));
        assert!(dump1.contains("node-quality-probe-4"));
        assert!(dump1.contains("质量检测-4"));

        // 原地从 purity_first 切换到 latency_first：自动清除旧子组并还原为扁平 url-test，无悬空引用且双遍幂等
        let mut v3: Value = serde_yaml::from_str(&dump2).unwrap();
        apply_quality_value(&mut v3, Some(&order), true, RegionStrategy::LatencyFirst).unwrap();
        let dump3 = serde_yaml::to_string(&v3).unwrap();
        assert!(!dump3.contains("新加坡-质量-T4c"));
        assert!(dump3.contains("type: url-test"));
        assert!(dump3.contains("SG-DC-1"));
        assert!(dump3.contains("US-Biz-1"));

        let mut v4: Value = serde_yaml::from_str(&dump3).unwrap();
        apply_quality_value(&mut v4, Some(&order), true, RegionStrategy::LatencyFirst).unwrap();
        let dump4 = serde_yaml::to_string(&v4).unwrap();
        assert_eq!(dump3, dump4, "in-place downgrade to latency_first must be idempotent");
    }

    #[test]
    fn latency_first_keeps_clean_region_url_test_untouched_and_locks_ai_fallback() {
        let yaml_src = r#"
proxies:
  - { name: "SG-Home", type: ss, server: a.example, port: 443 }
  - { name: "SG-DC-1", type: ss, server: b.example, port: 443 }
  - { name: "SG-DC-2", type: ss, server: c.example, port: 443 }
proxy-groups:
  - name: "新加坡-自动"
    type: url-test
    tolerance: 80
    include-all: true
    filter: "SG"
  - name: "新加坡-AI-自动"
    type: url-test
    tolerance: 100
    include-all: true
    filter: "SG"
"#;
        let order = OrderDocument {
            profile: "test".into(),
            updated_at: "2026-12-15 00:00:00".into(),
            region_strategy: "latency_first".into(),
            ai_strategy: "purity_balanced".into(),
            stats: OrderStats { total: 3, valid_quality: 3, elapsed_ms: 10, cache_hits: 0, queried: 3, api_fail: 0, ..Default::default() },
            fingerprint: OrderFingerprint {
                region_strategy: "latency_first".into(),
                ai_strategy: "purity_balanced".into(),
                region_first: BTreeMap::new(),
                regions: BTreeMap::new(),
                ai: BTreeMap::new(),
            },
            ai: BTreeMap::from([("新加坡-AI-自动".into(), vec!["SG-Home".into(), "SG-DC-1".into()])]),
            regions: BTreeMap::from([(
                "新加坡-自动".into(),
                vec![
                    TierGroup { tier: "T1".into(), rank: 1, nodes: vec!["SG-Home".into()] },
                    TierGroup { tier: "T4c".into(), rank: 6, nodes: vec!["SG-DC-1".into(), "SG-DC-2".into()] },
                ],
            )]),
            region_orders: BTreeMap::from([(
                "新加坡-自动".into(),
                vec!["SG-DC-1".into(), "SG-Home".into(), "SG-DC-2".into()],
            )]),
            summary: vec![],
            history: BTreeMap::new(),
        };

        let mut val: Value = serde_yaml::from_str(yaml_src).unwrap();
        apply_quality_value(&mut val, Some(&order), true, RegionStrategy::LatencyFirst).unwrap();
        let groups = val.get("proxy-groups").and_then(Value::as_sequence).unwrap();
        let sg_auto = groups
            .iter()
            .find(|g| g.get("name").and_then(Value::as_str) == Some("新加坡-自动"))
            .unwrap();
        assert_eq!(sg_auto.get("type").and_then(Value::as_str), Some("url-test"));
        assert_eq!(sg_auto.get("include-all").and_then(Value::as_bool), Some(true));
        assert_eq!(sg_auto.get("filter").and_then(Value::as_str), Some("SG"));

        let sg_ai = groups
            .iter()
            .find(|g| g.get("name").and_then(Value::as_str) == Some("新加坡-AI-自动"))
            .unwrap();
        assert_eq!(sg_ai.get("type").and_then(Value::as_str), Some("fallback"));
        assert_eq!(
            sg_ai.get("proxies").and_then(Value::as_sequence).unwrap()[0].as_str(),
            Some("SG-Home")
        );
    }

    #[test]
    fn quotes_yaml11_boolean_words_without_touching_true_false() {
        let sample = "find-process-mode: off\nipv6: false\nlazy: true\nitems:\n  - yes\n  - NO\n  - normal\n";
        let fixed = quote_yaml11_ambiguous_scalars(sample);
        assert!(fixed.contains("find-process-mode: 'off'\n"));
        assert!(fixed.contains("ipv6: false\n"));
        assert!(fixed.contains("lazy: true\n"));
        assert!(fixed.contains("  - 'yes'\n"));
        assert!(fixed.contains("  - 'NO'\n"));
        assert!(fixed.contains("  - normal\n"));
        // 幂等校验
        assert_eq!(fixed, quote_yaml11_ambiguous_scalars(&fixed));
    }

    #[test]
    fn weighted_fallback_writes_ordered_flat_fallback_and_downgrades_cleanly() {
        let yaml_src = r#"
proxies:
  - { name: "HK-Fast", type: ss, server: a.example, port: 443 }
  - { name: "HK-Mid", type: ss, server: b.example, port: 443 }
  - { name: "HK-Slow", type: ss, server: c.example, port: 443 }
proxy-groups:
  - name: "香港-自动"
    type: url-test
    tolerance: 80
    include-all: true
    filter: "HK"
"#;
        let order = OrderDocument {
            profile: "test".into(),
            updated_at: "2026-12-16 00:00:00".into(),
            region_strategy: "weighted_fallback".into(),
            ai_strategy: "purity_balanced".into(),
            stats: OrderStats::default(),
            fingerprint: OrderFingerprint::default(),
            ai: BTreeMap::new(),
            regions: BTreeMap::new(),
            region_orders: BTreeMap::from([(
                "香港-自动".into(),
                vec!["HK-Fast".into(), "HK-Mid".into(), "HK-Slow".into()],
            )]),
            summary: vec![],
            history: BTreeMap::new(),
        };

        let mut v1: Value = serde_yaml::from_str(yaml_src).unwrap();
        apply_quality_value(&mut v1, Some(&order), true, RegionStrategy::WeightedFallback).unwrap();
        let dump1 = serde_yaml::to_string(&v1).unwrap();

        let mut v2: Value = serde_yaml::from_str(&dump1).unwrap();
        apply_quality_value(&mut v2, Some(&order), true, RegionStrategy::WeightedFallback).unwrap();
        let dump2 = serde_yaml::to_string(&v2).unwrap();
        assert_eq!(dump1, dump2, "weighted_fallback hook must be idempotent");

        let groups = v2.get("proxy-groups").and_then(Value::as_sequence).unwrap();
        let hk = groups
            .iter()
            .find(|g| g.get("name").and_then(Value::as_str) == Some("香港-自动"))
            .unwrap();
        assert_eq!(hk.get("type").and_then(Value::as_str), Some("fallback"));
        assert!(hk.get("tolerance").is_none());
        assert!(hk.get("include-all").is_none());
        let proxies: Vec<&str> = hk
            .get("proxies")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(proxies, vec!["HK-Fast", "HK-Mid", "HK-Slow"]);

        // 原地切换回 latency_first：自动还原为扁平 url-test 并双遍幂等
        let mut v3: Value = serde_yaml::from_str(&dump2).unwrap();
        apply_quality_value(&mut v3, Some(&order), true, RegionStrategy::LatencyFirst).unwrap();
        let dump3 = serde_yaml::to_string(&v3).unwrap();
        let groups3 = v3.get("proxy-groups").and_then(Value::as_sequence).unwrap();
        let hk3 = groups3
            .iter()
            .find(|g| g.get("name").and_then(Value::as_str) == Some("香港-自动"))
            .unwrap();
        assert_eq!(hk3.get("type").and_then(Value::as_str), Some("url-test"));
        assert_eq!(hk3.get("tolerance").and_then(Value::as_i64), Some(80));

        let mut v4: Value = serde_yaml::from_str(&dump3).unwrap();
        apply_quality_value(&mut v4, Some(&order), true, RegionStrategy::LatencyFirst).unwrap();
        assert_eq!(dump3, serde_yaml::to_string(&v4).unwrap());
    }
}
