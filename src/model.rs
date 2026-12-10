use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub struct RegionSpec {
    pub region: &'static str,
    pub manual_group: &'static str,
    pub auto_group: &'static str,
    pub ai_group: Option<&'static str>,
}

pub const TARGET_REGIONS: &[RegionSpec] = &[
    RegionSpec {
        region: "香港",
        manual_group: "香港节点",
        auto_group: "香港-自动",
        ai_group: None,
    },
    RegionSpec {
        region: "台湾",
        manual_group: "台湾节点",
        auto_group: "台湾-自动",
        ai_group: None,
    },
    RegionSpec {
        region: "日本",
        manual_group: "日本节点",
        auto_group: "日本-自动",
        ai_group: Some("日本-AI-自动"),
    },
    RegionSpec {
        region: "新加坡",
        manual_group: "新加坡节点",
        auto_group: "新加坡-自动",
        ai_group: Some("新加坡-AI-自动"),
    },
    RegionSpec {
        region: "美国",
        manual_group: "美国节点",
        auto_group: "美国-自动",
        ai_group: Some("美国-AI-自动"),
    },
    RegionSpec {
        region: "越南",
        manual_group: "越南节点",
        auto_group: "越南-自动",
        ai_group: None,
    },
];

pub const AI_GROUPS: &[&str] = &["美国-AI-自动", "日本-AI-自动", "新加坡-AI-自动"];
pub const REGION_AUTO_GROUPS: &[&str] = &[
    "香港-自动",
    "台湾-自动",
    "日本-自动",
    "新加坡-自动",
    "美国-自动",
    "越南-自动",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredNode {
    pub region: String,
    pub manual_group: String,
    pub auto_group: String,
    pub ai_group: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProbeResult {
    pub name: String,
    pub ip: Option<String>,
    pub cc: String,
    pub aso: String,
    pub delay: Option<u32>,
    pub ai_delay: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpQuality {
    pub ip: String,
    pub source: String,
    #[serde(rename = "type")]
    pub ip_type: String,
    #[serde(default)]
    pub inferred: bool,
    #[serde(default)]
    pub organization: String,
    #[serde(default)]
    pub country: String,
    #[serde(rename = "isProxy", default)]
    pub is_proxy: bool,
    #[serde(rename = "isVpn", default)]
    pub is_vpn: bool,
    #[serde(rename = "isTor", default)]
    pub is_tor: bool,
    #[serde(rename = "isAbuser", default)]
    pub is_abuser: bool,
    #[serde(default)]
    pub checked_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredNode {
    pub name: String,
    pub ip: Option<String>,
    pub delay: Option<u32>,
    pub base_rank: u8,
    pub rank: u8,
    pub tier: String,
    #[serde(rename = "type")]
    pub ip_type: String,
    pub source: String,
    pub org: String,
    pub risk: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SummaryRow {
    pub region: String,
    pub name: String,
    pub ip: Option<String>,
    pub delay: Option<u32>,
    pub ai_delay: Option<u32>,
    pub base_rank: u8,
    pub rank: u8,
    pub tier: String,
    #[serde(rename = "type")]
    pub ip_type: String,
    pub source: String,
    pub org: String,
    pub risk: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TierGroup {
    pub tier: String,
    pub rank: u8,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TierFp {
    pub tier: String,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiFp {
    pub first: Option<String>,
    pub tiers: Vec<TierFp>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrderFingerprint {
    pub regions: BTreeMap<String, Vec<TierFp>>,
    pub ai: BTreeMap<String, AiFp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderStats {
    pub total: usize,
    pub valid_quality: usize,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub cache_hits: usize,
    #[serde(default)]
    pub queried: usize,
    #[serde(default)]
    pub api_fail: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderDocument {
    pub profile: String,
    pub updated_at: String,
    pub stats: OrderStats,
    pub fingerprint: OrderFingerprint,
    pub ai: BTreeMap<String, Vec<String>>,
    pub regions: BTreeMap<String, Vec<TierGroup>>,
    pub summary: Vec<SummaryRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunState {
    pub running: bool,
    pub stage: String,
    pub profile: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub batch_index: usize,
    #[serde(default)]
    pub batch_total: usize,
    pub done: usize,
    pub total: usize,
    pub started_at: String,
    pub finished_at: String,
    pub last_result: String,
    pub last_error: String,
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            running: false,
            stage: "idle".into(),
            profile: String::new(),
            mode: String::new(),
            batch_index: 0,
            batch_total: 0,
            done: 0,
            total: 0,
            started_at: String::new(),
            finished_at: String::new(),
            last_result: String::new(),
            last_error: String::new(),
        }
    }
}

pub fn tier_name(rank: u8) -> &'static str {
    match rank {
        1 => "T1",
        2 => "T2",
        3 => "T3",
        4 => "T4a",
        5 => "T4b",
        6 => "T4c",
        7 => "T5",
        _ => "T6",
    }
}

pub fn is_info_node(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.starts_with("traffic")
        || lower.starts_with("expire")
        || lower.starts_with("expiry")
        || lower.starts_with("expiration")
        || name.contains("剩余流量")
        || name.contains("套餐到期")
}

pub fn score_node(
    probe: &ProbeResult,
    delay: Option<u32>,
    cache: &HashMap<String, IpQuality>,
    delay_penalty_ms: u32,
) -> ScoredNode {
    let ip_opt = probe.ip.as_deref().filter(|s| !s.is_empty());
    let quality = ip_opt.and_then(|ip| cache.get(ip));
    let valid_delay = delay.filter(|&d| d > 0);

    let base_rank: u8 = if ip_opt.is_none() || valid_delay.is_none() {
        8
    } else if let Some(q) = quality {
        let t = q.ip_type.as_str();
        let high_risk = q.is_abuser || q.is_tor;
        let mid_risk = q.is_proxy || q.is_vpn;
        if high_risk {
            6
        } else if mid_risk && matches!(t, "residential" | "business" | "mobile") {
            4
        } else if mid_risk && t == "hosting" {
            5
        } else if t == "residential" {
            1
        } else if matches!(t, "business" | "mobile") {
            2
        } else if t == "hosting" {
            3
        } else {
            7
        }
    } else {
        7
    };

    let eff_rank = if base_rank < 6 && valid_delay.is_some_and(|d| d > delay_penalty_ms) {
        (base_rank + 2).min(6)
    } else {
        base_rank
    };

    let (ip_type, source, org, risk) = if let Some(q) = quality {
        let mut flags = Vec::new();
        if q.is_proxy {
            flags.push("Proxy");
        }
        if q.is_vpn {
            flags.push("Vpn");
        }
        if q.is_tor {
            flags.push("Tor");
        }
        if q.is_abuser {
            flags.push("Abuser");
        }
        let risk_str = if flags.is_empty() {
            "clean".to_string()
        } else {
            flags.join(",")
        };
        let org_str = if !q.organization.is_empty() {
            q.organization.clone()
        } else {
            probe.aso.clone()
        };
        (
            if q.ip_type.is_empty() {
                "unknown".to_string()
            } else {
                q.ip_type.clone()
            },
            if q.source.is_empty() {
                "-".to_string()
            } else {
                q.source.clone()
            },
            org_str,
            risk_str,
        )
    } else {
        (
            if ip_opt.is_some() {
                "unknown".to_string()
            } else {
                "offline".to_string()
            },
            "-".to_string(),
            probe.aso.clone(),
            "-".to_string(),
        )
    };

    ScoredNode {
        name: probe.name.clone(),
        ip: ip_opt.map(ToString::to_string),
        delay: valid_delay,
        base_rank,
        rank: eff_rank,
        tier: tier_name(eff_rank).to_string(),
        ip_type,
        source,
        org,
        risk,
    }
}

pub fn build_order_document(
    profile: &str,
    updated_at: String,
    nodes: &[DiscoveredNode],
    probes: &HashMap<String, ProbeResult>,
    cache: &HashMap<String, IpQuality>,
    prev_order: Option<&OrderDocument>,
    delay_penalty_ms: u32,
    elapsed_ms: u64,
    cache_hits: usize,
    queried: usize,
    api_fail: usize,
) -> OrderDocument {
    let mut uniq_names = HashSet::new();
    let mut valid_names = HashSet::new();

    for n in nodes {
        uniq_names.insert(n.name.as_str());
        if let Some(p) = probes.get(&n.name) {
            if let Some(ip) = p.ip.as_deref() {
                if cache.contains_key(ip) {
                    valid_names.insert(n.name.as_str());
                }
            }
        }
    }

    // 1. 常规 6 地区组：按非空档位动态分层（其他地区仅展示于 summary 明细，不写入 OpenClash 自动组）
    let mut regions_grouped: BTreeMap<String, Vec<&DiscoveredNode>> = BTreeMap::new();
    for n in nodes {
        if n.auto_group.is_empty() {
            continue;
        }
        regions_grouped
            .entry(n.auto_group.clone())
            .or_default()
            .push(n);
    }

    let mut regions_out: BTreeMap<String, Vec<TierGroup>> = BTreeMap::new();
    let mut regions_fp: BTreeMap<String, Vec<TierFp>> = BTreeMap::new();

    for (auto_group, group_nodes) in regions_grouped {
        let mut scored: Vec<ScoredNode> = group_nodes
            .iter()
            .map(|n| {
                let p = probes.get(&n.name).cloned().unwrap_or_else(|| ProbeResult {
                    name: n.name.clone(),
                    ..Default::default()
                });
                score_node(&p, p.delay, cache, delay_penalty_ms)
            })
            .collect();
        scored.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.delay.unwrap_or(99999).cmp(&b.delay.unwrap_or(99999)))
                .then_with(|| a.name.cmp(&b.name))
        });

        let mut tiers: Vec<TierGroup> = Vec::new();
        for s in scored {
            if let Some(last) = tiers.last_mut() {
                if last.rank == s.rank {
                    last.nodes.push(s.name);
                    continue;
                }
            }
            tiers.push(TierGroup {
                tier: s.tier,
                rank: s.rank,
                nodes: vec![s.name],
            });
        }

        let fp_tiers: Vec<TierFp> = tiers
            .iter()
            .map(|t| {
                let mut sorted_nodes = t.nodes.clone();
                sorted_nodes.sort();
                TierFp {
                    tier: t.tier.clone(),
                    nodes: sorted_nodes,
                }
            })
            .collect();

        regions_out.insert(auto_group.clone(), tiers);
        regions_fp.insert(auto_group, fp_tiers);
    }

    // 2. 3 个 AI 固定顺位组：OpenAI 延迟 + 8 档排序 + 最高档粘性第 1 顺位
    let mut ai_grouped: BTreeMap<String, Vec<&DiscoveredNode>> = BTreeMap::new();
    for n in nodes {
        if let Some(ai_g) = &n.ai_group {
            ai_grouped.entry(ai_g.clone()).or_default().push(n);
        }
    }

    let mut ai_out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ai_fp: BTreeMap<String, AiFp> = BTreeMap::new();

    for (ai_group, group_nodes) in ai_grouped {
        let has_ai = group_nodes.iter().any(|n| {
            probes
                .get(&n.name)
                .and_then(|p| p.ai_delay)
                .is_some_and(|d| d > 0)
        });
        let mut scored: Vec<ScoredNode> = group_nodes
            .iter()
            .map(|n| {
                let p = probes.get(&n.name).cloned().unwrap_or_else(|| ProbeResult {
                    name: n.name.clone(),
                    ..Default::default()
                });
                let d = if has_ai { p.ai_delay } else { p.delay };
                score_node(&p, d, cache, delay_penalty_ms)
            })
            .collect();
        scored.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.delay.unwrap_or(99999).cmp(&b.delay.unwrap_or(99999)))
                .then_with(|| a.name.cmp(&b.name))
        });

        let old_first = prev_order
            .and_then(|po| po.ai.get(&ai_group))
            .and_then(|v| v.first())
            .map(String::as_str);
        let best_rank = scored.first().map(|s| s.rank).unwrap_or(99);
        if let Some(of) = old_first {
            if let Some(pos) = scored
                .iter()
                .position(|s| s.name == of && s.rank == best_rank)
            {
                if pos > 0 {
                    let item = scored.remove(pos);
                    scored.insert(0, item);
                }
            }
        }

        let mut fp_tiers: Vec<TierFp> = Vec::new();
        let mut by_rank: BTreeMap<u8, Vec<String>> = BTreeMap::new();
        for s in &scored {
            by_rank.entry(s.rank).or_default().push(s.name.clone());
        }
        for (rk, mut nms) in by_rank {
            nms.sort();
            fp_tiers.push(TierFp {
                tier: tier_name(rk).to_string(),
                nodes: nms,
            });
        }

        let names: Vec<String> = scored.into_iter().map(|s| s.name).collect();
        ai_fp.insert(
            ai_group.clone(),
            AiFp {
                first: names.first().cloned(),
                tiers: fp_tiers,
            },
        );
        ai_out.insert(ai_group, names);
    }

    // 3. 精简明细表
    let mut seen_summary = HashSet::new();
    let mut summary: Vec<SummaryRow> = Vec::new();
    for n in nodes {
        if !seen_summary.insert(n.name.as_str()) {
            continue;
        }
        let p = probes.get(&n.name).cloned().unwrap_or_else(|| ProbeResult {
            name: n.name.clone(),
            ..Default::default()
        });
        let s = score_node(&p, p.delay, cache, delay_penalty_ms);
        summary.push(SummaryRow {
            region: n.region.clone(),
            name: s.name,
            ip: s.ip,
            delay: s.delay,
            ai_delay: p.ai_delay.filter(|&d| d > 0),
            base_rank: s.base_rank,
            rank: s.rank,
            tier: s.tier,
            ip_type: s.ip_type,
            source: s.source,
            org: s.org,
            risk: s.risk,
        });
    }
    summary.sort_by(|a, b| {
        a.region
            .cmp(&b.region)
            .then_with(|| a.rank.cmp(&b.rank))
            .then_with(|| a.delay.unwrap_or(99999).cmp(&b.delay.unwrap_or(99999)))
            .then_with(|| a.name.cmp(&b.name))
    });

    OrderDocument {
        profile: profile.to_string(),
        updated_at,
        stats: OrderStats {
            total: uniq_names.len(),
            valid_quality: valid_names.len(),
            elapsed_ms,
            cache_hits,
            queried,
            api_fail,
        },
        fingerprint: OrderFingerprint {
            regions: regions_fp,
            ai: ai_fp,
        },
        ai: ai_out,
        regions: regions_out,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_q(ip: &str, t: &str, proxy: bool, vpn: bool, tor: bool, abuser: bool) -> IpQuality {
        IpQuality {
            ip: ip.into(),
            source: "ipLocate".into(),
            ip_type: t.into(),
            inferred: false,
            organization: "TestOrg".into(),
            country: "US".into(),
            is_proxy: proxy,
            is_vpn: vpn,
            is_tor: tor,
            is_abuser: abuser,
            checked_at: 1000,
        }
    }

    #[test]
    fn eight_tiers_and_delay_penalty_match_spec() {
        let mut cache = HashMap::new();
        cache.insert("1.1.1.1".into(), mk_q("1.1.1.1", "residential", false, false, false, false));
        cache.insert("1.1.1.2".into(), mk_q("1.1.1.2", "business", false, false, false, false));
        cache.insert("1.1.1.3".into(), mk_q("1.1.1.3", "hosting", false, false, false, false));
        cache.insert("1.1.1.4".into(), mk_q("1.1.1.4", "residential", true, false, false, false));
        cache.insert("1.1.1.5".into(), mk_q("1.1.1.5", "hosting", false, true, false, false));
        cache.insert("1.1.1.6".into(), mk_q("1.1.1.6", "residential", false, false, false, true));

        let check = |ip: Option<&str>, d: Option<u32>, expect_rank: u8, expect_tier: &str| {
            let p = ProbeResult {
                name: "n".into(),
                ip: ip.map(Into::into),
                delay: d,
                ..Default::default()
            };
            let s = score_node(&p, d, &cache, 1500);
            assert_eq!(s.rank, expect_rank, "ip={ip:?} d={d:?}");
            assert_eq!(s.tier, expect_tier);
        };

        check(Some("1.1.1.1"), Some(80), 1, "T1");
        check(Some("1.1.1.2"), Some(190), 2, "T2");
        check(Some("1.1.1.3"), Some(25), 3, "T3");
        check(Some("1.1.1.4"), Some(80), 4, "T4a");
        check(Some("1.1.1.5"), Some(80), 5, "T4b");
        check(Some("1.1.1.6"), Some(80), 6, "T4c");
        check(Some("9.9.9.9"), Some(80), 7, "T5");
        check(None, Some(80), 8, "T6");
        check(Some("1.1.1.1"), None, 8, "T6");

        // >1500ms 自动降两档，最高降到 T4c (rank=6)
        check(Some("1.1.1.1"), Some(1600), 3, "T3");
        check(Some("1.1.1.5"), Some(1800), 6, "T4c");
    }

    #[test]
    fn ai_sticky_first_prevents_jitter_restart_but_switches_on_upgrade_or_degrade() {
        let mut cache = HashMap::new();
        cache.insert("2.2.2.1".into(), mk_q("2.2.2.1", "business", false, false, false, false));
        cache.insert("2.2.2.2".into(), mk_q("2.2.2.2", "business", false, false, false, false));

        let nodes = vec![
            DiscoveredNode {
                region: "美国".into(),
                manual_group: "美国节点".into(),
                auto_group: "美国-自动".into(),
                ai_group: Some("美国-AI-自动".into()),
                name: "US-1".into(),
            },
            DiscoveredNode {
                region: "美国".into(),
                manual_group: "美国节点".into(),
                auto_group: "美国-自动".into(),
                ai_group: Some("美国-AI-自动".into()),
                name: "US-2".into(),
            },
        ];

        let mut p1 = HashMap::new();
        p1.insert("US-1".into(), ProbeResult { name: "US-1".into(), ip: Some("2.2.2.1".into()), delay: Some(190), ai_delay: Some(210), ..Default::default() });
        p1.insert("US-2".into(), ProbeResult { name: "US-2".into(), ip: Some("2.2.2.2".into()), delay: Some(195), ai_delay: Some(230), ..Default::default() });
        let doc1 = build_order_document("test", "t1".into(), &nodes, &p1, &cache, None, 1500, 10, 0, 2, 0);
        assert_eq!(doc1.ai["美国-AI-自动"][0], "US-1");

        // 同档 US-2 延迟略微反超 US-1：粘性保持 US-1 在第 1 位，指纹不变（零重启）
        let mut p2 = HashMap::new();
        p2.insert("US-1".into(), ProbeResult { name: "US-1".into(), ip: Some("2.2.2.1".into()), delay: Some(195), ai_delay: Some(235), ..Default::default() });
        p2.insert("US-2".into(), ProbeResult { name: "US-2".into(), ip: Some("2.2.2.2".into()), delay: Some(188), ai_delay: Some(205), ..Default::default() });
        let doc2 = build_order_document("test", "t2".into(), &nodes, &p2, &cache, Some(&doc1), 1500, 10, 2, 0, 0);
        assert_eq!(doc2.ai["美国-AI-自动"][0], "US-1");
        assert_eq!(doc1.fingerprint, doc2.fingerprint);

        // 若 US-1 换成了 Abuser 脏 IP，立刻切到 US-2 且指纹变化
        cache.insert("2.2.2.1".into(), mk_q("2.2.2.1", "hosting", false, false, false, true));
        let doc3 = build_order_document("test", "t3".into(), &nodes, &p2, &cache, Some(&doc2), 1500, 10, 0, 1, 0);
        assert_eq!(doc3.ai["美国-AI-自动"][0], "US-2");
        assert_ne!(doc2.fingerprint, doc3.fingerprint);
    }
}
