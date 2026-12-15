use crate::config::RegionStrategy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub struct ScoringPolicy {
    pub delay_penalty_ms: u32,
    pub region_strategy: RegionStrategy,
    pub region_delay_gap_ms: u32,
    pub region_delay_ratio_pct: u32,
}

impl Default for ScoringPolicy {
    fn default() -> Self {
        Self {
            delay_penalty_ms: 1500,
            region_strategy: RegionStrategy::LatencyFirst,
            region_delay_gap_ms: 50,
            region_delay_ratio_pct: 180,
        }
    }
}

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
    #[serde(default)]
    pub region_strategy: String,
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
    #[serde(default)]
    pub region_strategy: String,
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

#[allow(clippy::too_many_arguments)]
pub fn build_order_document(
    profile: &str,
    updated_at: String,
    nodes: &[DiscoveredNode],
    probes: &HashMap<String, ProbeResult>,
    cache: &HashMap<String, IpQuality>,
    prev_order: Option<&OrderDocument>,
    policy: ScoringPolicy,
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
                score_node(&p, p.delay, cache, policy.delay_penalty_ms)
            })
            .collect();

        // 均衡模式：普通地区组内若高纯净度节点相对同区最快明显劣化，则降档兜底避免锁死慢节点
        if policy.region_strategy == RegionStrategy::Balanced {
            if let Some((best_delay, fastest_rank)) = scored
                .iter()
                .filter_map(|s| {
                    if s.rank < 8 {
                        s.delay.map(|d| (d, s.rank))
                    } else {
                        None
                    }
                })
                .min()
            {
                let demoted_rank = if fastest_rank >= 6 {
                    fastest_rank.min(7)
                } else {
                    (fastest_rank + 1).min(6)
                };
                for s in &mut scored {
                    if s.rank < demoted_rank {
                        if let Some(d) = s.delay {
                            let exceeds_gap =
                                d > best_delay.saturating_add(policy.region_delay_gap_ms);
                            let exceeds_ratio = u64::from(d) * 100
                                > u64::from(best_delay) * u64::from(policy.region_delay_ratio_pct);
                            if exceeds_gap && exceeds_ratio {
                                s.rank = demoted_rank;
                                s.tier = tier_name(demoted_rank).to_string();
                            }
                        }
                    }
                }
            }
        }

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

        if policy.region_strategy != RegionStrategy::LatencyFirst {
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
            regions_fp.insert(auto_group.clone(), fp_tiers);
        }

        regions_out.insert(auto_group, tiers);
    }

    // 2. 3 个 AI 固定顺位组：OpenAI 延迟 + 8 档排序 + 最高档粘性第 1 顺位（不受普通地区组策略削弱）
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
                score_node(&p, d, cache, policy.delay_penalty_ms)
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
        let s = score_node(&p, p.delay, cache, policy.delay_penalty_ms);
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

    let strategy_str = policy.region_strategy.as_str().to_string();
    OrderDocument {
        profile: profile.to_string(),
        updated_at,
        region_strategy: strategy_str.clone(),
        stats: OrderStats {
            total: uniq_names.len(),
            valid_quality: valid_names.len(),
            elapsed_ms,
            cache_hits,
            queried,
            api_fail,
        },
        fingerprint: OrderFingerprint {
            region_strategy: strategy_str,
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

        let policy = ScoringPolicy {
            delay_penalty_ms: 1500,
            region_strategy: RegionStrategy::PurityFirst,
            ..ScoringPolicy::default()
        };

        let mut p1 = HashMap::new();
        p1.insert("US-1".into(), ProbeResult { name: "US-1".into(), ip: Some("2.2.2.1".into()), delay: Some(190), ai_delay: Some(210), ..Default::default() });
        p1.insert("US-2".into(), ProbeResult { name: "US-2".into(), ip: Some("2.2.2.2".into()), delay: Some(195), ai_delay: Some(230), ..Default::default() });
        let doc1 = build_order_document("test", "t1".into(), &nodes, &p1, &cache, None, policy, 10, 0, 2, 0);
        assert_eq!(doc1.ai["美国-AI-自动"][0], "US-1");

        // 同档 US-2 延迟略微反超 US-1：粘性保持 US-1 在第 1 位，指纹不变（零重启）
        let mut p2 = HashMap::new();
        p2.insert("US-1".into(), ProbeResult { name: "US-1".into(), ip: Some("2.2.2.1".into()), delay: Some(195), ai_delay: Some(235), ..Default::default() });
        p2.insert("US-2".into(), ProbeResult { name: "US-2".into(), ip: Some("2.2.2.2".into()), delay: Some(188), ai_delay: Some(205), ..Default::default() });
        let doc2 = build_order_document("test", "t2".into(), &nodes, &p2, &cache, Some(&doc1), policy, 10, 2, 0, 0);
        assert_eq!(doc2.ai["美国-AI-自动"][0], "US-1");
        assert_eq!(doc1.fingerprint, doc2.fingerprint);

        // 若 US-1 换成了 Abuser 脏 IP，立刻切到 US-2 且指纹变化
        cache.insert("2.2.2.1".into(), mk_q("2.2.2.1", "hosting", false, false, false, true));
        let doc3 = build_order_document("test", "t3".into(), &nodes, &p2, &cache, Some(&doc2), policy, 10, 0, 1, 0);
        assert_eq!(doc3.ai["美国-AI-自动"][0], "US-2");
        assert_ne!(doc2.fingerprint, doc3.fingerprint);
    }

    #[test]
    fn balanced_demotes_slow_residential_in_region_group_without_weakening_ai_group() {
        let mut cache = HashMap::new();
        cache.insert("3.3.3.1".into(), mk_q("3.3.3.1", "residential", false, false, false, false));
        cache.insert("3.3.3.2".into(), mk_q("3.3.3.2", "hosting", false, false, false, true));
        cache.insert("3.3.3.3".into(), mk_q("3.3.3.3", "hosting", false, false, false, true));

        let nodes = vec![
            DiscoveredNode {
                region: "新加坡".into(),
                manual_group: "新加坡节点".into(),
                auto_group: "新加坡-自动".into(),
                ai_group: Some("新加坡-AI-自动".into()),
                name: "SG-Home-Slow".into(),
            },
            DiscoveredNode {
                region: "新加坡".into(),
                manual_group: "新加坡节点".into(),
                auto_group: "新加坡-自动".into(),
                ai_group: Some("新加坡-AI-自动".into()),
                name: "SG-DC-1".into(),
            },
            DiscoveredNode {
                region: "新加坡".into(),
                manual_group: "新加坡节点".into(),
                auto_group: "新加坡-自动".into(),
                ai_group: Some("新加坡-AI-自动".into()),
                name: "SG-DC-2".into(),
            },
        ];

        let mut probes = HashMap::new();
        probes.insert("SG-Home-Slow".into(), ProbeResult { name: "SG-Home-Slow".into(), ip: Some("3.3.3.1".into()), delay: Some(180), ai_delay: Some(260), ..Default::default() });
        probes.insert("SG-DC-1".into(), ProbeResult { name: "SG-DC-1".into(), ip: Some("3.3.3.2".into()), delay: Some(49), ai_delay: Some(210), ..Default::default() });
        probes.insert("SG-DC-2".into(), ProbeResult { name: "SG-DC-2".into(), ip: Some("3.3.3.3".into()), delay: Some(53), ai_delay: Some(220), ..Default::default() });

        // 1. Balanced：新加坡-自动中慢家宽降入 T4c 单池（不锁定慢家宽），AI 组仍死守 T1 家宽，明细表保留真实 T1
        let doc_bal = build_order_document(
            "test",
            "t1".into(),
            &nodes,
            &probes,
            &cache,
            None,
            ScoringPolicy {
                region_strategy: RegionStrategy::Balanced,
                ..ScoringPolicy::default()
            },
            10,
            0,
            3,
            0,
        );
        assert_eq!(doc_bal.regions["新加坡-自动"].len(), 1);
        assert_eq!(doc_bal.regions["新加坡-自动"][0].tier, "T4c");
        assert_eq!(doc_bal.ai["新加坡-AI-自动"][0], "SG-Home-Slow");
        assert_eq!(
            doc_bal.summary.iter().find(|r| r.name == "SG-Home-Slow").unwrap().tier,
            "T1"
        );

        // 2. LatencyFirst：普通地区组不进入指纹（防止普通区纯净度波动触发重启），策略切换必变指纹，AI 组仍死守 T1
        let doc_lat = build_order_document(
            "test",
            "t2".into(),
            &nodes,
            &probes,
            &cache,
            Some(&doc_bal),
            ScoringPolicy {
                region_strategy: RegionStrategy::LatencyFirst,
                ..ScoringPolicy::default()
            },
            10,
            3,
            0,
            0,
        );
        assert!(doc_lat.fingerprint.regions.is_empty());
        assert_eq!(doc_lat.fingerprint.region_strategy, "latency_first");
        assert_ne!(doc_bal.fingerprint, doc_lat.fingerprint);
        assert_eq!(doc_lat.ai["新加坡-AI-自动"][0], "SG-Home-Slow");

        // 3. PurityFirst：保留旧版 T1 -> T4c 分层行为
        let doc_pur = build_order_document(
            "test",
            "t3".into(),
            &nodes,
            &probes,
            &cache,
            Some(&doc_lat),
            ScoringPolicy {
                region_strategy: RegionStrategy::PurityFirst,
                ..ScoringPolicy::default()
            },
            10,
            3,
            0,
            0,
        );
        assert_eq!(doc_pur.regions["新加坡-自动"].len(), 2);
        assert_eq!(doc_pur.regions["新加坡-自动"][0].tier, "T1");
        assert_eq!(doc_pur.regions["新加坡-自动"][1].tier, "T4c");
    }

    #[test]
    fn balanced_preserves_fast_residential_in_high_baseline_region_like_us() {
        let mut cache = HashMap::new();
        cache.insert("4.4.4.1".into(), mk_q("4.4.4.1", "residential", false, false, false, false));
        cache.insert("4.4.4.2".into(), mk_q("4.4.4.2", "hosting", false, false, false, true));

        let nodes = vec![
            DiscoveredNode {
                region: "美国".into(),
                manual_group: "美国节点".into(),
                auto_group: "美国-自动".into(),
                ai_group: Some("美国-AI-自动".into()),
                name: "US-Home".into(),
            },
            DiscoveredNode {
                region: "美国".into(),
                manual_group: "美国节点".into(),
                auto_group: "美国-自动".into(),
                ai_group: Some("美国-AI-自动".into()),
                name: "US-DC".into(),
            },
        ];

        let mut probes = HashMap::new();
        probes.insert("US-Home".into(), ProbeResult { name: "US-Home".into(), ip: Some("4.4.4.1".into()), delay: Some(185), ai_delay: Some(210), ..Default::default() });
        probes.insert("US-DC".into(), ProbeResult { name: "US-DC".into(), ip: Some("4.4.4.2".into()), delay: Some(155), ai_delay: Some(190), ..Default::default() });

        let doc = build_order_document(
            "test",
            "t1".into(),
            &nodes,
            &probes,
            &cache,
            None,
            ScoringPolicy {
                region_strategy: RegionStrategy::Balanced,
                ..ScoringPolicy::default()
            },
            10,
            0,
            2,
            0,
        );
        assert_eq!(doc.regions["美国-自动"].len(), 2);
        assert_eq!(doc.regions["美国-自动"][0].tier, "T1");
        assert_eq!(doc.regions["美国-自动"][0].nodes, vec!["US-Home".to_string()]);
    }
}
