use crate::config::{AiStrategy, RegionStrategy, ResponseTarget};
use crate::stability::{History, Stability, WebProbe, SLOW_MS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const MAX_ORDER_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct ScoringPolicy {
    pub delay_penalty_ms: u32,
    pub region_strategy: RegionStrategy,
    pub ai_strategy: AiStrategy,
    pub region_delay_gap_ms: u32,
    pub region_delay_ratio_pct: u32,
    pub speedtest_enabled: bool,
    pub speedtest_top_k: usize,
    pub weight_purity: u8,
    pub weight_delay: u8,
    pub weight_speed: u8,
    pub sticky_score_margin: u8,
    pub speed_min_mbps: u32,
}

impl Default for ScoringPolicy {
    fn default() -> Self {
        Self {
            delay_penalty_ms: 1500,
            region_strategy: RegionStrategy::WeightedFallback,
            ai_strategy: AiStrategy::PurityBalanced,
            region_delay_gap_ms: 50,
            region_delay_ratio_pct: 180,
            speedtest_enabled: true,
            speedtest_top_k: 3,
            weight_purity: 25,
            weight_delay: 35,
            weight_speed: 40,
            sticky_score_margin: 5,
            speed_min_mbps: 15,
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
    #[serde(default)]
    pub speed_mbps: Option<f64>,
    #[serde(default)]
    pub speed_ttfb_ms: Option<u32>,
    #[serde(default)]
    pub speed_tested: bool,
    #[serde(skip)]
    pub history: History,
    #[serde(skip)]
    pub response: Option<WebProbe>,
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
    #[serde(default)]
    pub speed_mbps: Option<f64>,
    #[serde(default)]
    pub speed_ttfb_ms: Option<u32>,
    #[serde(default)]
    pub speed_tested: bool,
    #[serde(default)]
    pub composite_score: f64,
    #[serde(default)]
    pub stability_penalty: f64,
    #[serde(skip)]
    response_ms: Option<u32>,
    #[serde(skip)]
    web_penalty: f64,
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
    #[serde(default)]
    pub speed_mbps: Option<f64>,
    #[serde(default)]
    pub speed_ttfb_ms: Option<u32>,
    #[serde(default)]
    pub composite_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stability: Option<Stability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_target: Option<ResponseTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_stability: Option<Stability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_stability: Option<Stability>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct OrderFingerprint {
    #[serde(default)]
    pub region_strategy: String,
    #[serde(default)]
    pub ai_strategy: String,
    #[serde(default)]
    pub region_first: BTreeMap<String, Option<String>>,
    pub regions: BTreeMap<String, Vec<TierFp>>,
    pub ai: BTreeMap<String, AiFp>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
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
    #[serde(default)]
    pub speed_tested: usize,
    #[serde(default)]
    pub speed_cache_hits: usize,
    #[serde(default)]
    pub speed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderDocument {
    pub profile: String,
    pub updated_at: String,
    #[serde(default)]
    pub region_strategy: String,
    #[serde(default)]
    pub ai_strategy: String,
    pub stats: OrderStats,
    pub fingerprint: OrderFingerprint,
    pub ai: BTreeMap<String, Vec<String>>,
    pub regions: BTreeMap<String, Vec<TierGroup>>,
    #[serde(default)]
    pub region_orders: BTreeMap<String, Vec<String>>,
    pub summary: Vec<SummaryRow>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub history: BTreeMap<String, History>,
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

pub fn quality_tier_region(name: &str) -> Option<&str> {
    let (region, tier) = name.rsplit_once("-质量-")?;
    (!region.is_empty() && (1..=8).any(|rank| tier_name(rank) == tier)).then_some(region)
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
        speed_mbps: probe.speed_mbps.filter(|v| v.is_finite() && *v >= 0.0),
        speed_ttfb_ms: probe.speed_ttfb_ms,
        speed_tested: probe.speed_tested,
        composite_score: 0.0,
        stability_penalty: probe.history.regular().map_or(0.0, |v| v.penalty),
        response_ms: probe.response.map(|r| r.ms),
        web_penalty: probe.history.web().map_or(0.0, |v| v.penalty),
    }
}

fn score_ai_node(
    probe: &ProbeResult,
    has_ai: bool,
    cache: &HashMap<String, IpQuality>,
    delay_penalty_ms: u32,
) -> ScoredNode {
    let delay = if has_ai { probe.ai_delay } else { probe.delay };
    let mut node = score_node(probe, delay, cache, delay_penalty_ms);
    if has_ai {
        node.stability_penalty = probe.history.ai().map_or(0.0, |v| v.penalty);
        node.response_ms = None;
        node.web_penalty = 0.0;
    }
    node
}

// Never infer a broken region from a single endpoint failing for its entire
// pool. Compare only peers in this group, including during Top-K screening.
fn prepare_responses(group: &mut [ScoredNode]) {
    let working = group.iter().any(|s| s.rank < 8 && s.response_ms.is_some_and(|ms| ms > 0));
    for s in group {
        if !working {
            s.response_ms = None;
        } else if s.response_ms.is_some() {
            // One outage can affect both probes. Use the worse history once.
            s.stability_penalty = s.stability_penalty.max(s.web_penalty);
        }
    }
}

// 0..1. Leave room for ordinary long-haul handshakes. Three-second stalls
// lose most throughput credit. Failed GETs are handled separately.
fn wait_factor(ms: u32) -> f64 {
    if ms == 0 {
        1.0
    } else if ms <= SLOW_MS {
        f64::from(ms.saturating_sub(200)) / 3200.0
    } else {
        (0.25 + 0.75 * f64::from(ms - SLOW_MS) / 2000.0).min(1.0)
    }
}

impl ScoredNode {
    fn delay_credit(&self, best_delay: u32, policy: ScoringPolicy) -> f64 {
        if self.response_ms == Some(0) {
            return 0.0;
        }
        let native = delay_score_in_region(self.delay, best_delay, policy.delay_penalty_ms);
        self.response_ms.map_or(native, |ms| {
            0.35 * native + 65.0 * (1.0 - wait_factor(ms))
        })
    }

    fn speed_credit(&self) -> f64 {
        if self.response_ms == Some(0) {
            return 0.0;
        }
        let throughput = speed_score_for_mbps(self.speed_mbps, self.speed_tested);
        let web = self.response_ms.map_or(0.0, wait_factor);
        // Cached download TTFB is a weaker signal. Never replay it as a new GET.
        let download = self.speed_ttfb_ms.filter(|&ms| ms > 0).map_or(0.0, wait_factor);
        throughput * (1.0 - (0.90 * web).max(0.35 * download))
    }

    // Only for comparing candidates. Never replace the actual delay in the report.
    fn adjusted_delay(&self) -> u32 {
        if self.response_ms == Some(0) {
            return u32::MAX;
        }
        let ms = self.delay.unwrap_or(u32::MAX);
        let web = self.response_ms.map_or(0.0, wait_factor);
        ms.saturating_add((f64::from(ms.max(100)) * self.stability_penalty / 25.0).round() as u32)
            .saturating_add((web * 1000.0).round() as u32)
    }

    fn can_stick_to(&self, top: &Self, policy: ScoringPolicy) -> bool {
        self.rank < 8
            && (self.response_ms != Some(0) || top.response_ms == Some(0))
            && self.stability_penalty <= top.stability_penalty + f64::from(policy.sticky_score_margin)
            && self.response_ms.map_or(0.0, wait_factor)
                <= top.response_ms.map_or(0.0, wait_factor) + 0.10
    }
}

fn weighted_cmp(a: &ScoredNode, b: &ScoredNode) -> std::cmp::Ordering {
    // Even a usable node that scores zero must precede an offline node with cached speed.
    (a.rank >= 8).cmp(&(b.rank >= 8))
        .then_with(|| b.composite_score.total_cmp(&a.composite_score))
        .then_with(|| a.stability_penalty.total_cmp(&b.stability_penalty))
        .then_with(|| b.speed_mbps.unwrap_or(-1.0).total_cmp(&a.speed_mbps.unwrap_or(-1.0)))
        .then_with(|| a.delay.cmp(&b.delay))
        .then_with(|| a.rank.cmp(&b.rank))
        .then_with(|| a.name.cmp(&b.name))
}

fn sort_pure_ai(
    scored: &mut [ScoredNode],
    old: Option<&str>,
    policy: ScoringPolicy,
    stalled: impl Fn(&ScoredNode) -> bool,
    avoid_sticking: impl Fn(&ScoredNode) -> bool,
) {
    scored.sort_by(|a, b| {
        a.rank.cmp(&b.rank)
            .then_with(|| stalled(a).cmp(&stalled(b)))
            .then_with(|| b.composite_score.total_cmp(&a.composite_score))
            .then_with(|| a.stability_penalty.total_cmp(&b.stability_penalty))
            .then_with(|| a.delay.unwrap_or(u32::MAX).cmp(&b.delay.unwrap_or(u32::MAX)))
            .then_with(|| a.name.cmp(&b.name))
    });
    if let (Some(name), Some(top)) = (old, scored.first()) {
        if let Some(pos) = scored.iter().position(|s| {
            s.name == name && s.rank == top.rank && !avoid_sticking(s) && s.can_stick_to(top, policy)
        }) {
            scored[..=pos].rotate_right(1);
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SpeedRunStats {
    pub speed_tested: usize,
    pub speed_cache_hits: usize,
    pub speed_bytes: u64,
}

pub fn purity_score_for_rank(base_rank: u8) -> f64 {
    match base_rank {
        1 => 100.0,
        2 => 88.0,
        3 => 76.0,
        4 => 58.0,
        5 => 44.0,
        6 => 24.0,
        7 => 35.0,
        _ => 0.0,
    }
}

pub fn delay_score_in_region(delay: Option<u32>, best_delay: u32, delay_penalty_ms: u32) -> f64 {
    let Some(d) = delay.filter(|&x| x > 0) else {
        return 0.0;
    };
    if d >= delay_penalty_ms {
        return 5.0;
    }
    let baseline = best_delay.max(40) as f64;
    let diff = d.saturating_sub(best_delay) as f64;
    let ratio = diff / baseline;
    let abs_penalty = (d.saturating_sub(250) as f64) * 0.04;
    (100.0 - ratio * 45.0 - abs_penalty).clamp(5.0, 100.0)
}

pub fn speed_score_for_mbps(speed_mbps: Option<f64>, speed_tested: bool) -> f64 {
    if let Some(mbps) = speed_mbps.filter(|v| v.is_finite() && *v > 0.0) {
        let denom = (1.0 + 200.0_f64 / 15.0).ln();
        let raw = 100.0 * (1.0 + mbps / 15.0).ln() / denom;
        raw.clamp(0.0, 100.0)
    } else if speed_tested {
        // 实测失败或 0 Mbps（假活/断流）
        0.0
    } else {
        // 未进入决赛圈测速的中性保守分：低于实测高速节点，高于断流限速节点
        28.0
    }
}

pub fn compute_composite_score(
    s: &ScoredNode,
    best_delay: u32,
    policy: ScoringPolicy,
) -> f64 {
    if s.rank >= 8 || s.delay.is_none() || s.ip.is_none() {
        return 0.0;
    }
    let p_score = purity_score_for_rank(s.base_rank);
    let d_score = s.delay_credit(best_delay, policy);
    let s_score = s.speed_credit();

    let wp = f64::from(policy.weight_purity);
    let wd = f64::from(policy.weight_delay);
    let ws = f64::from(policy.weight_speed);
    let wsum = (wp + wd + ws).max(1.0);
    let mut score = (wp * p_score + wd * d_score + ws * s_score) / wsum;

    // 实测低速/断流惩罚：防止“低延迟但严重限速”的假快节点靠延迟分混进首位
    if s.speed_tested {
        let mbps = s.speed_mbps.unwrap_or(0.0);
        let min_m = f64::from(policy.speed_min_mbps.max(1));
        if mbps < 5.0 {
            score -= 25.0;
        } else if mbps < min_m {
            let deficit = (min_m - mbps) / min_m;
            score -= deficit * 15.0;
        }
    }

    // 超高延迟绝对惩罚
    if s.delay.is_some_and(|d| d > policy.delay_penalty_ms) {
        score -= 20.0;
    }

    ((score - s.stability_penalty).clamp(0.0, 100.0) * 10.0).round() / 10.0
}

fn prelim_score_no_speed(s: &ScoredNode, best_delay: u32, policy: ScoringPolicy) -> f64 {
    if s.rank >= 8 || s.delay.is_none() || s.ip.is_none() {
        return 0.0;
    }
    let p_score = purity_score_for_rank(s.base_rank);
    let d_score = s.delay_credit(best_delay, policy);
    let wp = f64::from(policy.weight_purity);
    let wd = f64::from(policy.weight_delay) + f64::from(policy.weight_speed) * 0.5;
    let wsum = (wp + wd).max(1.0);
    (wp * p_score + wd * d_score) / wsum - s.stability_penalty
}

/// 同组内优先保留仍稳定的旧首选、响应快的节点和高纯净度节点。
/// AI 按自己的检测结果补选，同一订阅内相同节点只下载一次。
pub fn select_speedtest_finalists(
    nodes: &[DiscoveredNode],
    probes: &HashMap<String, ProbeResult>,
    cache: &HashMap<String, IpQuality>,
    prev_order: Option<&OrderDocument>,
    policy: ScoringPolicy,
) -> Vec<String> {
    if !policy.speedtest_enabled {
        return Vec::new();
    }
    let top_k = policy.speedtest_top_k.clamp(1, 6);
    let mut selected: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_unique = |nm: String| {
        if seen.insert(nm.clone()) {
            selected.push(nm);
        }
    };

    // 1. 普通地区决赛圈
    let mut regions_grouped: BTreeMap<String, Vec<&DiscoveredNode>> = BTreeMap::new();
    for n in nodes {
        if !n.auto_group.is_empty() {
            regions_grouped
                .entry(n.auto_group.clone())
                .or_default()
                .push(n);
        }
    }

    for (auto_group, group_nodes) in regions_grouped {
        let mut scored: Vec<ScoredNode> = group_nodes
            .iter()
            .filter_map(|n| {
                let p = probes.get(&n.name)?;
                let s = score_node(p, p.delay, cache, policy.delay_penalty_ms);
                if s.rank < 8 && s.delay.is_some() && s.ip.is_some() {
                    Some(s)
                } else {
                    None
                }
            })
            .collect();
        if scored.is_empty() {
            continue;
        }
        prepare_responses(&mut scored);
        let best_delay = scored
            .iter()
            .filter_map(|s| s.delay)
            .min()
            .unwrap_or(100);

        let mut region_picks: Vec<String> = Vec::new();
        let mut reg_seen: HashSet<String> = HashSet::new();

        let Some(fastest) = scored.iter().min_by(|a, b| {
            a.adjusted_delay().cmp(&b.adjusted_delay())
                .then_with(|| a.rank.cmp(&b.rank))
                .then_with(|| a.name.cmp(&b.name))
        }) else { continue };

        // 旧首选慢响应或稳定性明显落后时，优先给健康候选实测名额。
        if let Some(prev_champ) = prev_order
            .and_then(|po| {
                po.region_orders
                    .get(&auto_group)
                    .and_then(|v| v.first())
                    .or_else(|| {
                        po.regions
                            .get(&auto_group)
                            .and_then(|ts| ts.first())
                            .and_then(|t| t.nodes.first())
                    })
            })
            .filter(|nm| scored.iter().any(|s| &s.name == *nm && s.can_stick_to(fastest, policy)))
        {
            if reg_seen.insert(prev_champ.clone()) {
                region_picks.push(prev_champ.clone());
            }
        }

        if region_picks.len() < top_k && reg_seen.insert(fastest.name.clone()) {
            region_picks.push(fastest.name.clone());
        }

        // 必选 C：同区最高纯净度档中延迟最快的节点（避免低延迟机房把优质家宽挤出决赛圈）
        if let Some(purest) = scored.iter().min_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.adjusted_delay().cmp(&b.adjusted_delay()))
                .then_with(|| a.name.cmp(&b.name))
        }) {
            if region_picks.len() < top_k && reg_seen.insert(purest.name.clone()) {
                region_picks.push(purest.name.clone());
            }
        }

        // 按初筛分补足至 top_k
        scored.sort_by(|a, b| {
            let sa = prelim_score_no_speed(a, best_delay, policy);
            let sb = prelim_score_no_speed(b, best_delay, policy);
            sb.total_cmp(&sa)
                .then_with(|| a.delay.unwrap_or(99999).cmp(&b.delay.unwrap_or(99999)))
                .then_with(|| a.name.cmp(&b.name))
        });
        for s in scored {
            if region_picks.len() >= top_k {
                break;
            }
            if reg_seen.insert(s.name.clone()) {
                region_picks.push(s.name);
            }
        }

        for nm in region_picks {
            push_unique(nm);
        }
    }

    // 2. 各 AI 组最高纯净度档前 2 名（与普通地区自动去重，极少增加测速数）
    let mut ai_grouped: BTreeMap<String, Vec<&DiscoveredNode>> = BTreeMap::new();
    for n in nodes {
        if let Some(ai_g) = &n.ai_group {
            ai_grouped.entry(ai_g.clone()).or_default().push(n);
        }
    }
    for (ai_group, group_nodes) in ai_grouped {
        let has_ai = group_nodes.iter().any(|n| {
            probes
                .get(&n.name)
                .and_then(|p| p.ai_delay)
                .is_some_and(|d| d > 0)
        });
        let mut scored: Vec<ScoredNode> = group_nodes
            .iter()
            .filter_map(|n| {
                let p = probes.get(&n.name)?;
                let s = score_ai_node(p, has_ai, cache, policy.delay_penalty_ms);
                if s.rank < 8 && s.delay.is_some() && s.ip.is_some() {
                    Some(s)
                } else {
                    None
                }
            })
            .collect();
        if scored.is_empty() {
            continue;
        }
        prepare_responses(&mut scored);
        scored.sort_by(|a, b| {
            a.rank
                .cmp(&b.rank)
                .then_with(|| a.adjusted_delay().cmp(&b.adjusted_delay()))
                .then_with(|| a.name.cmp(&b.name))
        });
        let best_rank = scored[0].rank;
        // 纳入旧 AI 冠军（若仍在最高档）
        if let Some(prev_ai) = prev_order
            .and_then(|po| po.ai.get(&ai_group))
            .and_then(|v| v.first())
            .filter(|nm| scored.iter().any(|s| &s.name == *nm && s.rank == best_rank))
        {
            push_unique(prev_ai.clone());
        }
        for s in scored.iter().filter(|s| s.rank == best_rank).take(2) {
            push_unique(s.name.clone());
        }
        // 非严格纯净度模式下，当 AI 最高档为 T1/T2 时，去重补充同区最快 1 个干净节点（rank <= 3），确保低速降档或三维评分有公平实测替补
        if policy.ai_strategy != AiStrategy::PurityStrict && best_rank < 3 {
            if let Some(clean_fast) = scored
                .iter()
                .filter(|s| s.rank <= 3)
                .min_by(|a, b| {
                    a.adjusted_delay().cmp(&b.adjusted_delay())
                        .then_with(|| a.rank.cmp(&b.rank))
                        .then_with(|| a.name.cmp(&b.name))
                })
            {
                push_unique(clean_fast.name.clone());
            }
        }
    }

    selected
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
    speed_stats: SpeedRunStats,
) -> OrderDocument {
    let prev_order = prev_order.filter(|doc| doc.profile == profile);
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

    // 1. 常规地区组：计算综合分并按策略生成有序队列 / 分层结构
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
    let mut region_orders_out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut regions_fp: BTreeMap<String, Vec<TierFp>> = BTreeMap::new();
    let mut region_first_fp: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut composite_by_name: HashMap<String, f64> = HashMap::new();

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

        prepare_responses(&mut scored);
        let best_delay = scored
            .iter()
            .filter_map(|s| if s.rank < 8 { s.delay } else { None })
            .min()
            .unwrap_or(100);
        for s in &mut scored {
            s.composite_score = compute_composite_score(s, best_delay, policy);
            composite_by_name.insert(s.name.clone(), s.composite_score);
        }

        // 综合评分降序的固定顺位（供 WeightedFallback 及看板展示）
        let mut weighted_sorted = scored.clone();
        weighted_sorted.sort_by(weighted_cmp);

        // 普通地区冠军防震荡粘性：若上次冠军仍在线且未低速/未超高延迟，且与新第 1 名分差 <= sticky_score_margin，保持首位
        if policy.region_strategy == RegionStrategy::WeightedFallback {
            let old_first = prev_order
                .and_then(|po| po.region_orders.get(&auto_group))
                .and_then(|v| v.first())
                .map(String::as_str);
            if let (Some(of), Some(top)) = (old_first, weighted_sorted.first()) {
                let top_score = top.composite_score;
                let margin = f64::from(policy.sticky_score_margin);
                let min_speed = f64::from(policy.speed_min_mbps);
                if let Some(pos) = weighted_sorted.iter().position(|s| {
                    let speed_ok = !s.speed_tested || s.speed_mbps.unwrap_or(0.0) >= min_speed;
                    let delay_ok = s.delay.is_some_and(|d| d <= policy.delay_penalty_ms);
                    s.name == of
                        && s.can_stick_to(top, policy)
                        && speed_ok
                        && delay_ok
                        && (top_score - s.composite_score) <= margin
                }) {
                    if pos > 0 {
                        let item = weighted_sorted.remove(pos);
                        weighted_sorted.insert(0, item);
                    }
                }
            }
        }

        let ordered_names: Vec<String> = weighted_sorted.iter().map(|s| s.name.clone()).collect();
        if policy.region_strategy == RegionStrategy::WeightedFallback {
            region_first_fp.insert(auto_group.clone(), ordered_names.first().cloned());
        }
        region_orders_out.insert(auto_group.clone(), ordered_names);

        // 均衡模式：普通地区组内若高纯净度节点相对同区最快明显劣化，则降档兜底避免锁死慢节点
        if policy.region_strategy == RegionStrategy::Balanced {
            if let Some((best_d, fastest_rank)) = scored
                .iter()
                .filter_map(|s| {
                    if s.rank < 8 {
                        s.delay.map(|_| (s.adjusted_delay(), s.rank))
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
                        if s.delay.is_some() {
                            let d = s.adjusted_delay();
                            let exceeds_gap =
                                d > best_d.saturating_add(policy.region_delay_gap_ms);
                            let exceeds_ratio = u64::from(d) * 100
                                > u64::from(best_d) * u64::from(policy.region_delay_ratio_pct);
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
                .then_with(|| a.adjusted_delay().cmp(&b.adjusted_delay()))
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

        if matches!(
            policy.region_strategy,
            RegionStrategy::Balanced | RegionStrategy::PurityFirst
        ) {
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

    // 2. 各 AI 固定顺位组：按策略应用 AI 专有成功率、抖动与旧首选保护。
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
                score_ai_node(&p, has_ai, cache, policy.delay_penalty_ms)
            })
            .collect();

        prepare_responses(&mut scored);
        let best_ai_delay = scored
            .iter()
            .filter_map(|s| if s.rank < 8 { s.delay } else { None })
            .min()
            .unwrap_or(150);
        for s in &mut scored {
            s.composite_score = compute_composite_score(s, best_ai_delay, policy);
        }

        let min_speed = f64::from(policy.speed_min_mbps);
        let is_stalled = |s: &ScoredNode| s.speed_tested && s.speed_mbps.unwrap_or(0.0) < 5.0;
        let is_slow = |s: &ScoredNode| s.speed_tested && s.speed_mbps.unwrap_or(0.0) < min_speed;

        let old_first = prev_order
            .and_then(|po| po.ai.get(&ai_group))
            .and_then(|v| v.first())
            .map(String::as_str);

        match policy.ai_strategy {
            AiStrategy::PurityBalanced => {
                // 纯净度优先 + 低速安全让位：仅影响 AI 组有效排序，不改变 summary 真实档位
                // 干净节点 (T1/T2/T3) 最高只降至 rank=3 (T3 同级)，绝不降到 T4a/T4b/T4c 脏 IP 之下
                for s in &mut scored {
                    if s.rank >= 7 {
                        continue;
                    }
                    let drop_steps: u8 = if is_stalled(s) || s.stability_penalty >= 20.0 {
                        2
                    } else if is_slow(s) || s.stability_penalty >= 10.0 {
                        1
                    } else {
                        0
                    };
                    if drop_steps > 0 {
                        let floor_rank = if s.rank <= 3 { 3 } else { 6 };
                        let new_rank = s.rank.saturating_add(drop_steps).min(floor_rank);
                        if new_rank > s.rank {
                            s.rank = new_rank;
                            s.tier = tier_name(new_rank).to_string();
                        }
                    }
                }
                sort_pure_ai(&mut scored, old_first, policy, is_stalled, is_slow);
            }
            AiStrategy::PurityStrict => {
                // 仅在同档内择优，保留严格纯净度边界。
                sort_pure_ai(&mut scored, old_first, policy, is_stalled, is_stalled);
            }
            AiStrategy::Weighted => {
                scored.sort_by(weighted_cmp);
                if let (Some(of), Some(top)) = (old_first, scored.first()) {
                    let top_score = top.composite_score;
                    let margin = f64::from(policy.sticky_score_margin);
                    if let Some(pos) = scored.iter().position(|s| {
                        let speed_ok = !s.speed_tested || s.speed_mbps.unwrap_or(0.0) >= min_speed;
                        let delay_ok = s.delay.is_some_and(|d| d <= policy.delay_penalty_ms);
                        s.name == of
                            && s.can_stick_to(top, policy)
                            && speed_ok
                            && delay_ok
                            && (top_score - s.composite_score) <= margin
                    }) {
                        if pos > 0 {
                            let item = scored.remove(pos);
                            scored.insert(0, item);
                        }
                    }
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

    // 3. 精简明细表（补齐其他地区节点的综合分与全部实测速度字段）
    let mut seen_summary = HashSet::new();
    let mut summary: Vec<SummaryRow> = Vec::new();
    let other_best_delay = nodes
        .iter()
        .filter(|n| n.auto_group.is_empty())
        .filter_map(|n| probes.get(&n.name).and_then(|p| p.delay).filter(|&d| d > 0))
        .min()
        .unwrap_or(100);

    for n in nodes {
        if !seen_summary.insert(n.name.as_str()) {
            continue;
        }
        let p = probes.get(&n.name).cloned().unwrap_or_else(|| ProbeResult {
            name: n.name.clone(),
            ..Default::default()
        });
        let s = score_node(&p, p.delay, cache, policy.delay_penalty_ms);
        let cscore = composite_by_name
            .get(&s.name)
            .copied()
            .unwrap_or_else(|| compute_composite_score(&s, other_best_delay, policy));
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
            speed_mbps: s.speed_mbps,
            speed_ttfb_ms: s.speed_ttfb_ms,
            composite_score: Some(cscore),
            stability: p.history.regular(),
            response_ms: p.response.map(|r| r.ms),
            response_target: p.response.map(|r| r.target),
            web_stability: p.response.and_then(|_| p.history.web()),
            ai_stability: p.history.ai(),
        });
    }
    summary.sort_by(|a, b| {
        a.region
            .cmp(&b.region)
            .then_with(|| {
                b.composite_score
                    .unwrap_or(0.0)
                    .total_cmp(&a.composite_score.unwrap_or(0.0))
            })
            .then_with(|| a.rank.cmp(&b.rank))
            .then_with(|| a.delay.unwrap_or(99999).cmp(&b.delay.unwrap_or(99999)))
            .then_with(|| a.name.cmp(&b.name))
    });

    let strategy_str = policy.region_strategy.as_str().to_string();
    let ai_strategy_str = policy.ai_strategy.as_str().to_string();
    OrderDocument {
        profile: profile.to_string(),
        updated_at,
        region_strategy: strategy_str.clone(),
        ai_strategy: ai_strategy_str.clone(),
        stats: OrderStats {
            total: uniq_names.len(),
            valid_quality: valid_names.len(),
            elapsed_ms,
            cache_hits,
            queried,
            api_fail,
            speed_tested: speed_stats.speed_tested,
            speed_cache_hits: speed_stats.speed_cache_hits,
            speed_bytes: speed_stats.speed_bytes,
        },
        fingerprint: OrderFingerprint {
            region_strategy: strategy_str,
            ai_strategy: ai_strategy_str,
            region_first: region_first_fp,
            regions: regions_fp,
            ai: ai_fp,
        },
        ai: ai_out,
        regions: regions_out,
        region_orders: region_orders_out,
        summary,
        history: probes.iter()
            .filter(|(name, p)| uniq_names.contains(name.as_str()) && !p.history.is_empty())
            .map(|(name, p)| (name.clone(), p.history.clone()))
            .collect(),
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
        let doc1 = build_order_document("test", "t1".into(), &nodes, &p1, &cache, None, policy, 10, 0, 2, 0, SpeedRunStats::default());
        assert_eq!(doc1.ai["美国-AI-自动"][0], "US-1");

        // 同档 US-2 延迟略微反超 US-1：粘性保持 US-1 在第 1 位，指纹不变（零重启）
        let mut p2 = HashMap::new();
        p2.insert("US-1".into(), ProbeResult { name: "US-1".into(), ip: Some("2.2.2.1".into()), delay: Some(195), ai_delay: Some(235), ..Default::default() });
        p2.insert("US-2".into(), ProbeResult { name: "US-2".into(), ip: Some("2.2.2.2".into()), delay: Some(188), ai_delay: Some(205), ..Default::default() });
        let doc2 = build_order_document("test", "t2".into(), &nodes, &p2, &cache, Some(&doc1), policy, 10, 2, 0, 0, SpeedRunStats::default());
        assert_eq!(doc2.ai["美国-AI-自动"][0], "US-1");
        assert_eq!(doc1.fingerprint, doc2.fingerprint);

        // 若 US-1 换成了 Abuser 脏 IP，立刻切到 US-2 且指纹变化
        cache.insert("2.2.2.1".into(), mk_q("2.2.2.1", "hosting", false, false, false, true));
        let doc3 = build_order_document("test", "t3".into(), &nodes, &p2, &cache, Some(&doc2), policy, 10, 0, 1, 0, SpeedRunStats::default());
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
            SpeedRunStats::default(),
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
            SpeedRunStats::default(),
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
            SpeedRunStats::default(),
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
            SpeedRunStats::default(),
        );
        assert_eq!(doc.regions["美国-自动"].len(), 2);
        assert_eq!(doc.regions["美国-自动"][0].tier, "T1");
        assert_eq!(doc.regions["美国-自动"][0].nodes, vec!["US-Home".to_string()]);
    }

    #[test]
    fn speedtest_finalists_selects_prev_champ_fastest_purest_and_ai_top2() {
        let mut cache = HashMap::new();
        cache.insert("5.5.5.1".into(), mk_q("5.5.5.1", "hosting", false, false, false, true)); // T4c fastest
        cache.insert("5.5.5.2".into(), mk_q("5.5.5.2", "residential", false, false, false, false)); // T1 purest
        cache.insert("5.5.5.3".into(), mk_q("5.5.5.3", "business", false, false, false, false)); // T2 prev champ
        cache.insert("5.5.5.4".into(), mk_q("5.5.5.4", "hosting", false, false, false, false)); // T3 extra
        cache.insert("5.5.5.5".into(), mk_q("5.5.5.5", "residential", false, false, false, false)); // T1 AI-2

        let nodes = vec![
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-Fast-DC".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-Pure-1".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-Prev-Champ".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-Extra".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-Pure-2".into() },
        ];

        let mut probes = HashMap::new();
        probes.insert("US-Fast-DC".into(), ProbeResult { name: "US-Fast-DC".into(), ip: Some("5.5.5.1".into()), delay: Some(130), ai_delay: Some(170), ..Default::default() });
        probes.insert("US-Pure-1".into(), ProbeResult { name: "US-Pure-1".into(), ip: Some("5.5.5.2".into()), delay: Some(210), ai_delay: Some(200), ..Default::default() });
        probes.insert("US-Prev-Champ".into(), ProbeResult { name: "US-Prev-Champ".into(), ip: Some("5.5.5.3".into()), delay: Some(180), ai_delay: Some(220), ..Default::default() });
        probes.insert("US-Extra".into(), ProbeResult { name: "US-Extra".into(), ip: Some("5.5.5.4".into()), delay: Some(260), ai_delay: Some(280), ..Default::default() });
        probes.insert("US-Pure-2".into(), ProbeResult { name: "US-Pure-2".into(), ip: Some("5.5.5.5".into()), delay: Some(240), ai_delay: Some(215), ..Default::default() });

        let prev = OrderDocument {
            profile: "test".into(),
            updated_at: "t0".into(),
            region_strategy: "weighted_fallback".into(),
            ai_strategy: "purity_balanced".into(),
            stats: OrderStats::default(),
            fingerprint: OrderFingerprint::default(),
            ai: BTreeMap::new(),
            regions: BTreeMap::new(),
            region_orders: BTreeMap::from([("美国-自动".into(), vec!["US-Prev-Champ".into()])]),
            summary: vec![],
            history: BTreeMap::new(),
        };

        let policy = ScoringPolicy {
            speedtest_top_k: 3,
            ..ScoringPolicy::default()
        };
        let finalists = select_speedtest_finalists(&nodes, &probes, &cache, Some(&prev), policy);
        // 地区必选：旧冠军 US-Prev-Champ + 最快 US-Fast-DC + 最纯净 US-Pure-1，叠加 AI 最高档前 2 名并入 US-Pure-2（去重）
        assert!(finalists.contains(&"US-Prev-Champ".to_string()));
        assert!(finalists.contains(&"US-Fast-DC".to_string()));
        assert!(finalists.contains(&"US-Pure-1".to_string()));
        assert!(finalists.contains(&"US-Pure-2".to_string()));
        assert!(!finalists.contains(&"US-Extra".to_string()));
        assert_eq!(finalists.len(), 4);
    }

    #[test]
    fn weighted_fallback_ranks_by_composite_score_and_penalizes_slow_nodes() {
        let mut cache = HashMap::new();
        cache.insert("6.6.6.1".into(), mk_q("6.6.6.1", "hosting", false, false, false, false)); // T3
        cache.insert("6.6.6.2".into(), mk_q("6.6.6.2", "hosting", false, false, false, false)); // T3
        cache.insert("6.6.6.3".into(), mk_q("6.6.6.3", "residential", false, false, false, false)); // T1

        let nodes = vec![
            DiscoveredNode { region: "香港".into(), manual_group: "香港节点".into(), auto_group: "香港-自动".into(), ai_group: None, name: "HK-Fast-180M".into() },
            DiscoveredNode { region: "香港".into(), manual_group: "香港节点".into(), auto_group: "香港-自动".into(), ai_group: None, name: "HK-Slow-8M".into() },
            DiscoveredNode { region: "香港".into(), manual_group: "香港节点".into(), auto_group: "香港-自动".into(), ai_group: None, name: "HK-Stalled-2M".into() },
        ];

        let mut probes = HashMap::new();
        probes.insert("HK-Fast-180M".into(), ProbeResult {
            name: "HK-Fast-180M".into(),
            ip: Some("6.6.6.1".into()),
            delay: Some(42),
            speed_mbps: Some(180.0),
            speed_ttfb_ms: Some(75),
            speed_tested: true,
            ..Default::default()
        });
        probes.insert("HK-Slow-8M".into(), ProbeResult {
            name: "HK-Slow-8M".into(),
            ip: Some("6.6.6.2".into()),
            delay: Some(38),
            speed_mbps: Some(8.0),
            speed_ttfb_ms: Some(120),
            speed_tested: true,
            ..Default::default()
        });
        probes.insert("HK-Stalled-2M".into(), ProbeResult {
            name: "HK-Stalled-2M".into(),
            ip: Some("6.6.6.3".into()),
            delay: Some(45),
            speed_mbps: Some(2.0),
            speed_ttfb_ms: Some(300),
            speed_tested: true,
            ..Default::default()
        });

        let doc = build_order_document(
            "test",
            "t1".into(),
            &nodes,
            &probes,
            &cache,
            None,
            ScoringPolicy::default(),
            100,
            0,
            3,
            0,
            SpeedRunStats { speed_tested: 3, speed_cache_hits: 0, speed_bytes: 15_000_000 },
        );
        let order = &doc.region_orders["香港-自动"];
        assert_eq!(order[0], "HK-Fast-180M");
        assert_eq!(order[2], "HK-Stalled-2M", "严重限速 <5Mbps 应受到额外断流重罚垫底");
        assert_eq!(doc.fingerprint.region_first.get("香港-自动"), Some(&Some("HK-Fast-180M".to_string())));
        assert_eq!(doc.stats.speed_tested, 3);
    }

    #[test]
    fn weighted_fallback_sticky_margin_prevents_jitter_but_switches_on_speed_drop() {
        let mut cache = HashMap::new();
        cache.insert("7.7.7.1".into(), mk_q("7.7.7.1", "business", false, false, false, false));
        cache.insert("7.7.7.2".into(), mk_q("7.7.7.2", "business", false, false, false, false));

        let nodes = vec![
            DiscoveredNode { region: "日本".into(), manual_group: "日本节点".into(), auto_group: "日本-自动".into(), ai_group: None, name: "JP-1".into() },
            DiscoveredNode { region: "日本".into(), manual_group: "日本节点".into(), auto_group: "日本-自动".into(), ai_group: None, name: "JP-2".into() },
        ];

        let policy = ScoringPolicy {
            region_strategy: RegionStrategy::WeightedFallback,
            sticky_score_margin: 5,
            speed_min_mbps: 15,
            ..ScoringPolicy::default()
        };

        let mut p1 = HashMap::new();
        p1.insert("JP-1".into(), ProbeResult { name: "JP-1".into(), ip: Some("7.7.7.1".into()), delay: Some(60), speed_mbps: Some(120.0), speed_tested: true, ..Default::default() });
        p1.insert("JP-2".into(), ProbeResult { name: "JP-2".into(), ip: Some("7.7.7.2".into()), delay: Some(65), speed_mbps: Some(110.0), speed_tested: true, ..Default::default() });
        let doc1 = build_order_document("test", "t1".into(), &nodes, &p1, &cache, None, policy, 10, 0, 2, 0, SpeedRunStats::default());
        assert_eq!(doc1.region_orders["日本-自动"][0], "JP-1");

        // JP-2 仅略微领先（分差 <= 5）：粘性保护 JP-1 继续坐首位，指纹不变（零重启）
        let mut p2 = HashMap::new();
        p2.insert("JP-1".into(), ProbeResult { name: "JP-1".into(), ip: Some("7.7.7.1".into()), delay: Some(64), speed_mbps: Some(115.0), speed_tested: true, ..Default::default() });
        p2.insert("JP-2".into(), ProbeResult { name: "JP-2".into(), ip: Some("7.7.7.2".into()), delay: Some(60), speed_mbps: Some(130.0), speed_tested: true, ..Default::default() });
        let doc2 = build_order_document("test", "t2".into(), &nodes, &p2, &cache, Some(&doc1), policy, 10, 2, 0, 0, SpeedRunStats::default());
        assert_eq!(doc2.region_orders["日本-自动"][0], "JP-1");
        assert_eq!(doc1.fingerprint, doc2.fingerprint);

        // JP-1 掉速至 6 Mbps (< speed_min_mbps=15)：立刻失去粘性保护并切换为 JP-2，指纹变化
        let mut p3 = HashMap::new();
        p3.insert("JP-1".into(), ProbeResult { name: "JP-1".into(), ip: Some("7.7.7.1".into()), delay: Some(64), speed_mbps: Some(6.0), speed_tested: true, ..Default::default() });
        p3.insert("JP-2".into(), ProbeResult { name: "JP-2".into(), ip: Some("7.7.7.2".into()), delay: Some(60), speed_mbps: Some(130.0), speed_tested: true, ..Default::default() });
        let doc3 = build_order_document("test", "t3".into(), &nodes, &p3, &cache, Some(&doc2), policy, 10, 2, 0, 0, SpeedRunStats::default());
        assert_eq!(doc3.region_orders["日本-自动"][0], "JP-2");
        assert_ne!(doc2.fingerprint, doc3.fingerprint);
    }

    #[test]
    fn ai_group_keeps_purity_first_breaks_ties_by_speed_and_demotes_stalled() {
        let mut cache = HashMap::new();
        cache.insert("8.8.8.1".into(), mk_q("8.8.8.1", "residential", false, false, false, false)); // T1
        cache.insert("8.8.8.2".into(), mk_q("8.8.8.2", "residential", false, false, false, false)); // T1
        cache.insert("8.8.8.3".into(), mk_q("8.8.8.3", "hosting", false, false, false, false)); // T3

        let nodes = vec![
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T1-A".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T1-B".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T3-Fast".into() },
        ];

        let mut p1 = HashMap::new();
        p1.insert("US-T1-A".into(), ProbeResult { name: "US-T1-A".into(), ip: Some("8.8.8.1".into()), delay: Some(180), ai_delay: Some(200), speed_mbps: Some(40.0), speed_tested: true, ..Default::default() });
        p1.insert("US-T1-B".into(), ProbeResult { name: "US-T1-B".into(), ip: Some("8.8.8.2".into()), delay: Some(185), ai_delay: Some(205), speed_mbps: Some(140.0), speed_tested: true, ..Default::default() });
        p1.insert("US-T3-Fast".into(), ProbeResult { name: "US-T3-Fast".into(), ip: Some("8.8.8.3".into()), delay: Some(140), ai_delay: Some(150), speed_mbps: Some(300.0), speed_tested: true, ..Default::default() });

        let doc1 = build_order_document("test", "t1".into(), &nodes, &p1, &cache, None, ScoringPolicy::default(), 10, 0, 3, 0, SpeedRunStats::default());
        // AI 组严格坚守 T1 优先于 T3，但同 T1 档内高速节点 US-T1-B 胜出
        assert_eq!(doc1.ai["美国-AI-自动"][0], "US-T1-B");
        assert_eq!(doc1.ai["美国-AI-自动"][1], "US-T1-A");
        assert_eq!(doc1.ai["美国-AI-自动"][2], "US-T3-Fast");

        // 若 US-T1-B 断流 (<5Mbps)，立刻放弃粘性保护让位于同档正常节点 US-T1-A
        let mut p2 = p1.clone();
        p2.get_mut("US-T1-B").unwrap().speed_mbps = Some(1.5);
        let doc2 = build_order_document("test", "t2".into(), &nodes, &p2, &cache, Some(&doc1), ScoringPolicy::default(), 10, 3, 0, 0, SpeedRunStats::default());
        assert_eq!(doc2.ai["美国-AI-自动"][0], "US-T1-A");
        assert_ne!(doc1.fingerprint, doc2.fingerprint);
    }

    #[test]
    fn ai_group_demotes_slow_t2_to_clean_t3_but_never_below_dirty_t4() {
        let mut cache = HashMap::new();
        cache.insert("9.9.9.1".into(), mk_q("9.9.9.1", "business", false, false, false, false)); // T2 clean
        cache.insert("9.9.9.2".into(), mk_q("9.9.9.2", "hosting", false, false, false, false)); // T3 clean
        cache.insert("9.9.9.3".into(), mk_q("9.9.9.3", "hosting", false, false, false, true)); // T4c abuser

        let nodes_with_t3 = vec![
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T2-Slow".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T3-Clean-Fast".into() },
            DiscoveredNode { region: "美国".into(), manual_group: "美国节点".into(), auto_group: "美国-自动".into(), ai_group: Some("美国-AI-自动".into()), name: "US-T4c-Dirty-Fast".into() },
        ];

        let mut probes = HashMap::new();
        probes.insert("US-T2-Slow".into(), ProbeResult { name: "US-T2-Slow".into(), ip: Some("9.9.9.1".into()), delay: Some(210), ai_delay: Some(1100), speed_mbps: Some(5.3), speed_tested: true, ..Default::default() });
        probes.insert("US-T3-Clean-Fast".into(), ProbeResult { name: "US-T3-Clean-Fast".into(), ip: Some("9.9.9.2".into()), delay: Some(176), ai_delay: Some(390), speed_mbps: Some(171.0), speed_tested: true, ..Default::default() });
        probes.insert("US-T4c-Dirty-Fast".into(), ProbeResult { name: "US-T4c-Dirty-Fast".into(), ip: Some("9.9.9.3".into()), delay: Some(170), ai_delay: Some(360), speed_mbps: Some(210.0), speed_tested: true, ..Default::default() });

        let doc1 = build_order_document("test", "t1".into(), &nodes_with_t3, &probes, &cache, None, ScoringPolicy::default(), 10, 0, 3, 0, SpeedRunStats::default());
        assert_eq!(doc1.ai["美国-AI-自动"], vec!["US-T3-Clean-Fast", "US-T2-Slow", "US-T4c-Dirty-Fast"]);
        // 明细表 summary 仍保留真实 IP 纯净度 T2，不伪造
        assert_eq!(doc1.summary.iter().find(|r| r.name == "US-T2-Slow").unwrap().tier, "T2");

        // 无 T3 clean 时，低速 T2 绝不降到 T4c 脏 IP 之下，守住 AI 账号纯净度底线
        let nodes_no_t3 = vec![nodes_with_t3[0].clone(), nodes_with_t3[2].clone()];
        let doc2 = build_order_document("test", "t2".into(), &nodes_no_t3, &probes, &cache, None, ScoringPolicy::default(), 10, 0, 2, 0, SpeedRunStats::default());
        assert_eq!(doc2.ai["美国-AI-自动"], vec!["US-T2-Slow", "US-T4c-Dirty-Fast"]);

        // 切换为 PurityStrict：死守最高纯净度档，即便 T2 仅 5.3Mbps 也排在 T3 171Mbps 之前
        let doc_strict = build_order_document(
            "test",
            "t3".into(),
            &nodes_with_t3,
            &probes,
            &cache,
            Some(&doc1),
            ScoringPolicy {
                ai_strategy: AiStrategy::PurityStrict,
                ..ScoringPolicy::default()
            },
            10,
            3,
            0,
            0,
            SpeedRunStats::default(),
        );
        assert_eq!(doc_strict.ai["美国-AI-自动"][0], "US-T2-Slow");
        assert_eq!(doc_strict.ai_strategy, "purity_strict");
        assert_ne!(doc1.fingerprint, doc_strict.fingerprint);

        // 切换为 Weighted：按三维综合评分排序，高速节点直接胜出
        let doc_weighted = build_order_document(
            "test",
            "t4".into(),
            &nodes_no_t3,
            &probes,
            &cache,
            Some(&doc2),
            ScoringPolicy {
                ai_strategy: AiStrategy::Weighted,
                ..ScoringPolicy::default()
            },
            10,
            2,
            0,
            0,
            SpeedRunStats::default(),
        );
        assert_eq!(doc_weighted.ai["美国-AI-自动"][0], "US-T4c-Dirty-Fast");
        assert_eq!(doc_weighted.ai_strategy, "weighted");
        assert_ne!(doc2.fingerprint, doc_weighted.fingerprint);
    }

    #[test]
    fn unstable_winner_loses_without_crossing_profiles_or_mixing_ai_and_regular() {
        let nodes: Vec<_> = ["old", "steady"].iter().map(|n| DiscoveredNode {
            name: n.to_string(), region: "R".into(), manual_group: "R节点".into(),
            auto_group: "R-自动".into(), ai_group: Some("R-AI-自动".into()),
        }).collect();
        let cache = HashMap::from([("192.0.2.1".to_string(), mk_q("192.0.2.1", "business", false, false, false, false))]);
        let mut probes: HashMap<_,_> = nodes.iter().map(|n| (n.name.clone(), ProbeResult {
            name:n.name.clone(), ip:Some("192.0.2.1".into()), delay:Some(100), ai_delay:Some(100),
            speed_mbps:Some(80.0), speed_tested:true, ..Default::default()
        })).collect();
        let make = |probes: &HashMap<String, ProbeResult>, prior, policy| build_order_document(
            "one", "now".into(), &nodes, probes, &cache, prior, policy, 0, 0, 0, 0, SpeedRunStats::default()
        );
        let policy = ScoringPolicy::default();
        let old = make(&probes, None, policy);
        assert_eq!(old.ai["R-AI-自动"][0], "old");
        assert_eq!(old.region_orders["R-自动"][0], "old");
        let p = probes.get_mut("old").unwrap();
        p.delay = Some(95);
        p.ai_delay = Some(95);
        for t in 1..=8 {
            let delay = if t%2 == 1 { 0 } else { 95 };
            p.history = History::update(Some(&p.history), None, t*60, t*60, Some(delay), Some(95));
        }
        let normal = make(&probes, Some(&old), policy);
        assert_eq!(normal.region_orders["R-自动"][0], "steady");
        assert_eq!(normal.ai["R-AI-自动"][0], "old");
        let p = probes.get_mut("old").unwrap();
        for t in 9..=16 {
            p.history = History::update(Some(&p.history), None, t*60, t*60, None, Some(if t%2==1 { 400 } else { 95 }));
        }
        for strategy in [AiStrategy::Weighted, AiStrategy::PurityStrict, AiStrategy::PurityBalanced] {
            let doc = make(&probes, Some(&old), ScoringPolicy {ai_strategy:strategy, ..policy});
            assert_eq!(doc.ai["R-AI-自动"][0], "steady");
            assert_eq!(doc.region_orders["R-自动"][0], "steady");
            let roundtrip: OrderDocument = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
            assert_eq!(roundtrip.history["old"].regular().unwrap().success_pct, 50.0);
            assert_eq!(roundtrip.history["old"].ai().unwrap().success_pct, 100.0);
        }
        let mut legacy = serde_json::to_value(&old).unwrap();
        legacy.as_object_mut().unwrap().remove("history");
        let mut other: OrderDocument = serde_json::from_value(legacy).unwrap();
        assert!(other.history.is_empty());
        other.profile = "two".into();
        other.ai.get_mut("R-AI-自动").unwrap().reverse();
        probes.get_mut("old").unwrap().history = History::default();
        assert_eq!(make(&probes, Some(&other), policy).ai["R-AI-自动"][0], "old");
        probes.remove("old");
        let no_old = make(&probes, None, policy);
        assert_eq!(no_old.region_orders["R-自动"][0], "steady");
        assert!(no_old.history.is_empty());
    }

    #[test]
    fn actual_get_beats_cached_bandwidth_without_borrowing_a_faster_backup() {
        let policy = ScoringPolicy { speedtest_top_k: 1, ..Default::default() };
        let data = [
            ("legacy", "X", 17, Some(206.6), 3562),
            ("responsive", "X", 71, None, 118),
            ("alternate", "Y", 12, Some(255.0), 85),
            ("unpaired", "", 5, Some(500.0), 10),
        ];
        let mut nodes = Vec::new();
        let mut probes = HashMap::new();
        let ip = "192.0.2.7";
        let cache = HashMap::from([(ip.to_owned(), mk_q(ip, "hosting", false, false, false, false))]);
        for (name, region, delay, speed_mbps, _) in data {
            nodes.push(DiscoveredNode {
                name: name.into(), region: region.into(), manual_group: format!("{region}节点"),
                auto_group: if region.is_empty() { String::new() } else { format!("{region}-自动") },
                ai_group: None,
            });
            probes.insert(name.to_owned(), ProbeResult {
                name: name.to_owned(), delay: Some(delay), ip: Some(ip.to_owned()), speed_mbps,
                speed_tested: speed_mbps.is_some(), ai_delay: Some(80), ..Default::default()
            });
        }
        let rank = |nodes: &[DiscoveredNode], p: &HashMap<_, _>, prev| build_order_document(
            "A", "t".into(), nodes, p, &cache, prev, policy, 0, 0, 0, 0, SpeedRunStats::default()
        );
        let old = rank(&nodes, &probes, None);
        assert_eq!(old.region_orders["X-自动"][0], "legacy");
        for (name, _, _, _, ms) in data {
            let p = probes.get_mut(name).unwrap();
            let target = ResponseTarget::Google;
            p.response = Some(WebProbe { target, ms, at: 100 });
            p.history.record_web(target, p.response, 100);
        }
        let next = rank(&nodes, &probes, Some(&old));
        assert_eq!(next.region_orders["X-自动"], ["responsive", "legacy"]);
        assert_eq!(next.region_orders["Y-自动"], ["alternate"]);
        assert_eq!(next.region_orders.len(), 2);
        assert_eq!(select_speedtest_finalists(&nodes, &probes, &cache, Some(&old), policy),
            ["responsive", "alternate"]);
        let row = next.summary.iter().find(|n| n.name == "legacy").unwrap();
        assert_eq!((row.delay, row.response_ms, row.speed_mbps), (Some(17), Some(3562), Some(206.6)));
        assert_eq!(row.web_stability.unwrap().slow_pct, 100.0);
        assert_eq!(row.web_stability.unwrap().samples, 1);
        let json = serde_json::to_vec(&next).unwrap();
        let back: OrderDocument = serde_json::from_slice(&json).unwrap();
        assert_eq!(back.history["legacy"].web().unwrap().samples, 1);

        // The same leaf has a good AI probe. Keep its AI ranking independent.
        for n in nodes.iter_mut().filter(|n| n.region == "X") {
            n.ai_group = Some("X-AI-自动".into());
        }
        let separate = rank(&nodes, &probes, Some(&old));
        assert_eq!(separate.ai["X-AI-自动"][0], "legacy");
        assert_eq!(separate.region_orders["X-自动"][0], "responsive");

        // If this endpoint fails on every primary, a healthy backup in another
        // group must not disable the primary's own outage protection.
        for name in ["legacy", "responsive"] {
            let p = probes.get_mut(name).unwrap();
            for t in 2..=9 {
                p.response = Some(WebProbe { target: ResponseTarget::Google, ms: 0, at: t * 100 });
                p.history.record_web(ResponseTarget::Google, p.response, t * 100);
            }
        }
        let outage = rank(&nodes, &probes, Some(&old));
        assert_eq!(outage.region_orders, old.region_orders);
        for row in outage.summary.iter().filter(|r| r.region == "X") {
            let original = old.summary.iter().find(|s| s.name == row.name).unwrap();
            assert_eq!(row.composite_score, original.composite_score);
            assert_eq!(row.response_ms, Some(0));
        }
    }

    #[test]
    fn slow_or_failed_get_loses_stickiness_and_download_ttfb_has_bounded_effect() {
        let p = ProbeResult {
            name: "candidate".into(), ip: Some("192.0.2.8".into()), delay: Some(35),
            speed_mbps: Some(200.0), speed_tested: true, ..Default::default()
        };
        let base = score_node(&p, p.delay, &HashMap::new(), 1500);
        let policy = ScoringPolicy { sticky_score_margin: 30, ..Default::default() };
        let fast = ScoredNode { response_ms: Some(145), ..base.clone() };
        let score = |s: &ScoredNode| compute_composite_score(s, 35, policy);
        let mut last = score(&fast);
        for ms in [400, 1000, 1800, 3000] {
            let s = ScoredNode { response_ms: Some(ms), ..base.clone() };
            assert!(score(&s) < last);
            last = score(&s);
            if ms >= 1000 {
                assert!(!s.can_stick_to(&fast, policy));
            }
        }
        let failed = ScoredNode { response_ms: Some(0), ..base.clone() };
        assert!(score(&failed) < last);
        assert!(!failed.can_stick_to(&fast, policy));
        let high_ttfb = ScoredNode { speed_ttfb_ms: Some(3600), ..fast.clone() };
        assert!(score(&high_ttfb) < score(&fast) && score(&high_ttfb) > last);
        let both = ScoredNode { speed_ttfb_ms: Some(3600), ..failed.clone() };
        assert_eq!(score(&both), score(&failed));
        let offline = ScoredNode { rank: 8, ..fast.clone() };
        assert_eq!(score(&offline), 0.0);
        assert!(weighted_cmp(&fast, &offline).is_lt());
    }

    #[test]
    fn stable_peer_beats_peak_speed_after_recovery_without_double_counting_history() {
        let target = ResponseTarget::Google;
        let ip = "192.0.2.99";
        let cache = HashMap::from([(ip.to_owned(), mk_q(ip, "hosting", false, false, false, false))]);
        let mut p = ProbeResult {
            name: "fast".into(), ip: Some(ip.to_owned()), delay: Some(25),
            speed_mbps: Some(200.0), speed_tested: true, ..Default::default()
        };
        for i in 1..=8 {
            let at = 60 * i;
            let failed = i == 1 || i == 4;
            p.history = History::update(Some(&p.history), None, at, at,
                Some(if failed { 0 } else { 25 }), Some(80));
            p.response = Some(WebProbe { target, at, ms: if failed { 0 } else { 140 } });
            p.history.record_web(target, p.response, at);
        }
        let mut other = p.clone();
        other.name = "stable".into();
        other.speed_mbps = Some(100.0);
        other.history = History::default();
        let fast = score_node(&p, p.delay, &cache, 1500);
        let stable = score_node(&other, other.delay, &cache, 1500);
        let mut group = [fast, stable];
        prepare_responses(&mut group);
        assert_eq!(group[0].stability_penalty, 12.5);
        let policy = ScoringPolicy::default();
        assert!(compute_composite_score(&group[1], 25, policy) > compute_composite_score(&group[0], 25, policy));
        assert!(!group[0].can_stick_to(&group[1], policy));
        let mut ai = [score_ai_node(&p, true, &cache, 1500)];
        prepare_responses(&mut ai);
        assert_eq!(ai[0].stability_penalty, 0.0);
        assert!(ai[0].response_ms.is_none());
    }
}
