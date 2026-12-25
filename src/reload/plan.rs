//! Build a candidate from the *running* document. The subscription file can
//! lack device-specific DNS, listeners and secondary providers.
use crate::config::RegionStrategy;
use crate::hook::{apply_quality_with_tails, quote_yaml11_ambiguous_scalars, PROBE_GROUP_PREFIX};
use crate::model::{quality_tier_region, OrderDocument};
use serde_json::Value as Json;
use serde_yaml::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Group {
    kind: String,
    members: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Snapshot {
    groups: BTreeMap<String, Group>,
    pub(super) selected: BTreeMap<String, String>,
    global_default: Option<String>,
}

impl Snapshot {
    pub(super) fn read(root: &Json) -> Result<Self, String> {
        let mut state = Self::default();
        for (name, v) in root["proxies"].as_object().ok_or("控制器缺少代理组")? {
            let Some(all) = v["all"].as_array() else { continue };
            let kind = v["type"].as_str().ok_or("控制器缺少组类型")?;
            let members = all.iter().map(|s| s.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>().ok_or("控制器组成员无效")?;
            if kind == "Selector" {
                let now = v["now"].as_str().ok_or("控制器缺少手选结果")?;
                if !members.iter().any(|v| v == now) {
                    return Err("控制器手选目标不在组内".into());
                }
                state.selected.insert(name.clone(), now.to_owned());
            }
            // GLOBAL enumerates generated tier groups as well. Its selection,
            // rather than its synthetic membership, must survive a tier change.
            if name != "GLOBAL" {
                state.groups.insert(name.clone(), Group { kind: kind.into(), members });
            } else {
                state.global_default = members.first().cloned();
            }
        }
        Ok(state)
    }

    pub(super) fn same_groups(&self, other: &Self) -> bool {
        self.groups == other.groups
    }

    // Only a reset to the selector's first candidate can be repaired
    // automatically. Preserve a new non-default choice made during the PUT.
    pub(super) fn reset(&self, name: &str) -> bool {
        let first = if name == "GLOBAL" {
            self.global_default.as_ref()
        } else {
            self.groups.get(name).and_then(|g| g.members.first())
        };
        first.is_some() && first == self.selected.get(name)
    }

    pub(super) fn preserve_choices(&mut self, actual: &Self) {
        for (key, saved) in &mut self.selected {
            if !actual.reset(key) && self.groups.get(key) == actual.groups.get(key) {
                if let Some(choice) = actual.selected.get(key) {
                    saved.clone_from(choice);
                }
            }
        }
    }
}

fn name(v: &Value) -> Result<&str, String> {
    v["name"].as_str().filter(|n| !n.is_empty()).ok_or("配置包含无名节点或组".into())
}

fn named(items: &[Value]) -> Result<BTreeMap<&str, &Value>, String> {
    let mut result = BTreeMap::new();
    for v in items {
        if result.insert(name(v)?, v).is_some() {
            return Err("配置中有重复名称".into());
        }
    }
    Ok(result)
}

fn proxy_list(v: &Value) -> Result<Vec<String>, String> {
    v["proxies"].as_sequence().ok_or("组缺少静态候选")?.iter()
        .map(|n| n.as_str().map(str::to_owned).ok_or_else(|| "组成员必须是名称".into()))
        .collect()
}

fn group(v: &Value) -> Result<Group, String> {
    let kind = match v["type"].as_str() {
        Some("fallback") => "Fallback",
        Some("url-test") => "URLTest",
        _ => return Err("只允许更新自动候选组".into()),
    };
    Ok(Group { kind: kind.into(), members: proxy_list(v)? })
}

fn equal_set(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().collect::<HashSet<_>>() == b.iter().collect()
}

struct Source<'a> {
    groups: BTreeMap<&'a str, &'a Value>,
    leaves: HashSet<String>,
    live: &'a Snapshot,
    providers: bool,
}

impl Source<'_> {
    // Only the leading block owned by this report is sortable. An intervening
    // subgroup is a boundary, never a pool of additional candidates.
    fn primary(&self, key: &str, ranked: &[String], used: &mut HashSet<String>)
        -> Result<(Value, Vec<String>), String>
    {
        let row = *self.groups.get(key).ok_or("运行文件缺少报告中的组")?;
        let current = self.live.groups.get(key).ok_or("控制器缺少报告中的组")?;
        let mut remaining: HashSet<_> = ranked.iter().cloned().collect();
        if ranked.is_empty() || remaining.len() != ranked.len() || !remaining.is_subset(&self.leaves) {
            return Err("报告节点重复、为空或不在运行配置中".into());
        }
        let mut base = row.clone();
        let mapping = base.as_mapping_mut().ok_or("代理组格式不正确")?;
        let allowed = crate::membership::allowed(mapping, &self.leaves, self.providers)
            .ok_or("动态来源无法安全重建，保留原配置")?;
        let dynamic = ["include-all", "include-all-proxies"].iter()
            .any(|k| row[*k].as_bool() == Some(true));
        let mut primary = Vec::new();
        let mut tail = Vec::new();
        if dynamic {
            if allowed != remaining || !equal_set(&current.members, ranked)
                || row["proxies"].as_sequence().is_some_and(|seq| seq.iter().any(|n|
                    !n.as_str().is_some_and(|s| remaining.contains(s))))
            {
                return Err("动态组与报告候选不一致".into());
            }
            primary = current.members.clone();
            remaining.clear();
        } else {
            let declared = group(row)?;
            if &declared != current {
                return Err("控制器与运行文件顺位不一致".into());
            }
            let region = key.strip_suffix("-自动").ok_or("不支持的自动组")?;
            for item in declared.members {
                if remaining.is_empty() {
                    tail.push(item);
                    continue;
                }
                if remaining.remove(&item) && allowed.contains(&item) {
                    primary.push(item);
                    continue;
                }
                let tier = self.groups.get(item.as_str()).filter(|t|
                    quality_tier_region(&item) == Some(region)
                    && t["type"] == "url-test" && t["hidden"] == true
                    && t["empty-fallback"] == "REJECT"
                ).ok_or("主节点与其他策略交错，拒绝跨组重排")?;
                let sub = group(tier)?;
                let static_members = crate::membership::allowed(
                    tier.as_mapping().ok_or("分层格式不正确")?,
                    &self.leaves,
                    self.providers,
                ).ok_or("分层包含未确认的动态来源")?;
                if ["include-all", "include-all-proxies"].iter().any(|k| tier[*k] == true)
                    || sub.members.is_empty() || sub.members.len() != static_members.len()
                    || self.live.groups.get(&item) != Some(&sub)
                    || !used.insert(item)
                {
                    return Err("分层成员变化或被其他策略共用".into());
                }
                for leaf in sub.members {
                    if !remaining.remove(&leaf) {
                        return Err("分层成员不属于本组".into());
                    }
                    primary.push(leaf);
                }
            }
        }
        if !remaining.is_empty() || tail.iter().any(|n| ranked.contains(n) || used.contains(n)) {
            return Err("主节点集合与报告不一致".into());
        }
        for key in ["include-all", "include-all-proxies", "filter"] {
            mapping.remove(key);
        }
        mapping.insert("proxies".into(), Value::Sequence(primary.into_iter().map(Value::String).collect()));
        if !matches!((row["type"].as_str(), current.kind.as_str()),
            (Some("url-test"), "URLTest") | (Some("fallback"), "Fallback"))
        {
            return Err("自动组类型变化".into());
        }
        Ok((base, tail))
    }
}

pub(super) struct Plan {
    pub(super) yaml: String,
    pub(super) expected: Snapshot,
}

// For OpenClash's block lists, move the existing scalar lines (including
// quoting, escapes and inline comments). Fall back to the verified group
// serializer for flow syntax or a structural change such as a new tier.
fn reorder_lines(raw: &str, old: &[Value], new: &[Value]) -> Option<String> {
    if old.len() != new.len() {
        return None;
    }
    let mut lines: Vec<_> = raw.split_inclusive('\n').collect();
    let header = lines.iter().position(|s| s.trim_end() == "proxy-groups:")?;
    let start = header + 1;
    let first = *lines[start..].iter().find(|s| !s.trim().is_empty() && !s.trim_start().starts_with('#'))?;
    let indent = first.len() - first.trim_start_matches(' ').len();
    let item = format!("{}- ", " ".repeat(indent));
    let field = format!("{}  proxies:", " ".repeat(indent));
    let mut offsets = Vec::new();
    let mut end = lines.len();
    for (index, line) in lines.iter().enumerate().skip(start) {
        if line.starts_with(&item) {
            offsets.push(index);
        } else if !line.starts_with([' ', '#']) && !line.trim().is_empty() {
            end = index;
            break;
        }
    }
    if offsets.len() != old.len() {
        return None;
    }
    offsets.push(end);
    for (i, (a, b)) in old.iter().zip(new).enumerate() {
        if a == b { continue; }
        let before = proxy_list(a).ok()?;
        let after = proxy_list(b).ok()?;
        if before.len() != after.len() { return None; }
        let mut rows = offsets[i]..offsets[i+1];
        let pos = rows.find(|&j| lines[j].trim_end() == field)? + 1;
        let stop = pos.checked_add(before.len())?;
        if stop > offsets[i+1] { return None; }
        let slice = &mut lines[pos..stop];
        if !slice.iter().all(|s| s.trim_start().starts_with("- ")) ||
            serde_yaml::from_str::<Vec<String>>(&slice.concat()).ok()? != before {
            return None;
        }
        let mut originals: BTreeMap<_,_> = before.iter().zip(slice.iter().copied()).collect();
        for (slot, node) in slice.iter_mut().zip(&after) {
            *slot = originals.remove(node)?;
        }
    }
    Some(lines.concat())
}

// Serialize the group section alone, preserving all other runtime lines.
// Verify the complete result by parsing it again before calling the core.
fn render(raw: &str, expected: &Value) -> Result<String, String> {
    let section = serde_yaml::to_string(&expected["proxy-groups"])
        .map_err(|_| "无法生成代理组")?;
    let mut output = String::with_capacity(raw.len());
    let mut found = false;
    let mut skipping = false;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("proxy-groups:") && !found {
            found = true;
            skipping = true;
            output.push_str("proxy-groups:\n");
            output.push_str(&quote_yaml11_ambiguous_scalars(&section));
            continue;
        }
        if skipping && (line.starts_with([' ', '\t', '-', '#']) || line.trim().is_empty()) {
            continue;
        }
        skipping = false;
        output.push_str(line);
    }
    if !found || serde_yaml::from_str::<Value>(&output).ok().as_ref() != Some(expected) {
        return Err("无法无损替换代理组，保留原配置".into());
    }
    Ok(output)
}

pub(super) fn build(raw: &str, live: &Snapshot, doc: &OrderDocument, strategy: RegionStrategy)
    -> Result<Plan, String>
{
    let mut root: Value = serde_yaml::from_str(raw).map_err(|_| "运行 YAML 解析失败")?;
    let rows = root["proxy-groups"].as_sequence().ok_or("运行文件缺少代理组")?;
    let source = Source {
        groups: named(rows)?,
        leaves: named(root["proxies"].as_sequence().ok_or("运行文件缺少节点")?)?
            .keys().map(|s| s.to_string()).collect(),
        live,
        providers: root["proxy-providers"].as_mapping().is_some_and(|m| !m.is_empty()),
    };
    if source.groups.keys().any(|n| source.leaves.contains(*n)) {
        return Err("节点与组重名".into());
    }
    let mut targets = BTreeMap::new();
    let mut used = HashSet::new();
    let mut isolated = Vec::new();
    for (key, ranked) in doc.region_orders.iter().chain(doc.ai.iter()) {
        if !key.ends_with("-自动") || key.ends_with("-AI-自动") != doc.ai.contains_key(key)
            || targets.contains_key(key)
        {
            return Err("报告的自动组归属不明确".into());
        }
        if strategy == RegionStrategy::LatencyFirst && !doc.ai.contains_key(key) {
            continue;
        }
        let (base, tail) = source.primary(key, ranked, &mut used)?;
        targets.insert(key.clone(), (ranked, tail));
        isolated.push(base);
    }
    if targets.is_empty() {
        return Ok(Plan { yaml: raw.into(), expected: live.clone() });
    }

    // Reuse the normal hook for strategy conversion and purity tier generation.
    // It only sees the validated primary block. Neither the hook's probe slots
    // nor its synthetic listeners are copied to the running document.
    let mut template = Value::Mapping(Default::default());
    template["proxy-groups"] = Value::Sequence(isolated);
    template["proxies"] = Value::Sequence(source.leaves.iter().map(|n| {
        let mut leaf = Value::Mapping(Default::default());
        leaf["name"] = Value::String(n.clone());
        leaf
    }).collect());
    let with_tail = targets.iter().filter(|(_, (_, tail))| !tail.is_empty())
        .map(|(name, _)| name.as_str()).collect();
    apply_quality_with_tails(&mut template, Some(doc), true, strategy, &with_tail)?;
    let mut generated = BTreeMap::new();
    let mut replacements = BTreeMap::new();
    for item in template["proxy-groups"].as_sequence().ok_or("未生成自动组")? {
        let key = name(item)?;
        if key.starts_with(&format!("{PROBE_GROUP_PREFIX}-")) && item["type"] == "select" {
            continue;
        }
        if targets.contains_key(key) {
            replacements.insert(key.to_owned(), item.clone());
        } else {
            if quality_tier_region(key).is_none() || source.leaves.contains(key)
                || (source.groups.contains_key(key) && !used.contains(key))
            {
                return Err("质量分层名称冲突".into());
            }
            let mut tier = item.clone();
            if let Some(prev) = source.groups.get(key) {
                if equal_set(&proxy_list(prev)?, &proxy_list(item)?) {
                    tier = (*prev).clone();
                }
            }
            generated.insert(key.to_owned(), tier);
        }
    }
    let mut expected = live.clone();
    for key in &used {
        expected.groups.remove(key);
    }
    for (key, (ranked, tail)) in &targets {
        let updated = replacements.get_mut(key).ok_or("重建结果缺少目标组")?;
        let old = source.groups[key.as_str()];
        let mut wanted = group(updated)?;
        let mut flat = Vec::new();
        for member in &wanted.members {
            if let Some(tier) = generated.get(member) {
                flat.extend(proxy_list(tier)?);
            } else {
                flat.push(member.clone());
            }
        }
        let fixed = doc.ai.contains_key(key) || strategy == RegionStrategy::WeightedFallback;
        if !equal_set(&flat, ranked) || (fixed && flat != **ranked) {
            return Err("重建前后主节点不一致".into());
        }
        if wanted.kind == "URLTest" {
            if !tail.is_empty() {
                return Err("无法将带后备链的组直接改为测速组".into());
            }
            // A native URLTest chooses in real time. Score-only fluctuations
            // must not reorder it or cause a reload.
            if old["type"] == "url-test" {
                *updated = old.clone();
                continue;
            }
        }
        wanted.members.extend_from_slice(tail);
        if old["type"] == updated["type"] && !["include-all", "include-all-proxies"].iter()
            .any(|k| old[*k].as_bool() == Some(true))
        {
            *updated = old.clone();
        }
        updated["proxies"] = Value::Sequence(wanted.members.iter().cloned().map(Value::String).collect());
        expected.groups.insert(key.clone(), wanted);
    }
    for (key, row) in &generated {
        expected.groups.insert(key.clone(), group(row)?);
    }
    let mut out = Vec::with_capacity(rows.len() + generated.len());
    for row in rows {
        let key = name(row)?;
        if used.contains(key) {
            if let Some(replacement) = generated.remove(key) {
                out.push(replacement);
            }
        } else if let Some(replacement) = replacements.remove(key) {
            out.push(replacement);
        } else {
            if row["proxies"].as_sequence().is_some_and(|list|
                list.iter().any(|v| v.as_str().is_some_and(|n| used.contains(n))))
            {
                return Err("其他策略引用了自动分层".into());
            }
            out.push(row.clone());
        }
    }
    out.extend(generated.into_values());
    if expected == *live {
        return Ok(Plan { yaml: raw.into(), expected });
    }
    let reordered = reorder_lines(raw, rows, &out);
    root["proxy-groups"] = Value::Sequence(out);
    let yaml = match reordered {
        Some(yaml) if serde_yaml::from_str::<Value>(&yaml).ok().as_ref() == Some(&root) => yaml,
        _ => render(raw, &root)?,
    };
    Ok(Plan { yaml, expected })
}
