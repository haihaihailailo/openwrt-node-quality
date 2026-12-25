use crate::config::{
    atomic_write, format_timestamp_local, load_config, now_unix, rotate_and_append_log, AppConfig,
    Paths,
};
use crate::hook::load_order;
use crate::mihomo::MihomoClient;
use crate::quality::build_proxied_agent;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use ureq::Agent;

pub const DEFAULT_SPEEDTEST_URL: &str = "https://speed.cloudflare.com/__down?bytes=50000000";
pub const MAX_SPEED_CACHE_ENTRIES: usize = 500;
const UA: &str = concat!("openwrt-node-quality/", env!("CARGO_PKG_VERSION"));
const READ_BUF_SIZE: usize = 32 * 1024; // 32 KiB 固定读缓冲区，流式丢弃零堆膨胀
const WARMUP_MS: u64 = 400; // 单线程剔除 TCP 慢启动预热窗口
const MULTI_WARMUP_MS: u64 = 600; // 多线程剔除多流建连与慢启动预热窗口
const MAX_STREAM_ROUNDS: usize = 6; // 单流提前 EOF 时最多续拉轮数，兼容 25/50MB 小文件 URL 跑满千兆

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpeedSample {
    pub speed_mbps: f64,
    pub ttfb_ms: u32,
    pub bytes: u64,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub threads: usize,
    pub checked_at: u64,
    pub ok: bool,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpeedtestState {
    pub running: bool,
    pub target: String,
    pub resolved_node: String,
    #[serde(default)]
    pub chain: Vec<String>,
    pub profile: String,
    pub started_at: String,
    pub finished_at: String,
    pub result: Option<SpeedSample>,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveGroupChoice {
    pub group: String,
    pub node: String,
    pub chain: Vec<String>,
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || is_cgnat_v4(v4)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_unique_local_v6(v6)
                || is_unicast_link_local_v6(v6)
        }
    }
}

fn is_cgnat_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

fn is_unique_local_v6(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xfe00) == 0xfc00
}

fn is_unicast_link_local_v6(v6: Ipv6Addr) -> bool {
    (v6.segments()[0] & 0xffc0) == 0xfe80
}

/// 严格校验用户配置的测速 URL：仅允许公网 http/https，防止内网/环回 SSRF 与畸形注入
pub fn validate_speedtest_url(raw: &str) -> Result<(), String> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 512 {
        return Err("测速 URL 不能为空且长度不得超过 512 字符".into());
    }
    if url.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err("测速 URL 包含空白或控制字符".into());
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| "测速 URL 必须以 https:// 或 http:// 开头".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("测速 URL 主机部分非法（不允许包含凭据）".into());
    }
    let host = if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err("测速 URL IPv6 主机格式无效".into());
        };
        &authority[1..end]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".internal")
    {
        return Err("测速 URL 禁止指向本地或内网域名".into());
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err("测速 URL 禁止指向回环、私网或保留 IP 地址".into());
        }
    } else if !lower.contains('.') {
        return Err("测速 URL 主机必须为有效公网域名或公网 IP".into());
    }
    Ok(())
}

/// 通过指定隔离代理 Agent 执行流式单线程限流测速（时间 + 字节双封顶，不落盘，不占堆内存）
pub fn measure_download_speed(
    agent: &Agent,
    url: &str,
    max_secs: u64,
    max_bytes: u64,
) -> SpeedSample {
    let checked_at = now_unix();
    if let Err(e) = validate_speedtest_url(url) {
        return SpeedSample {
            checked_at,
            ok: false,
            error: e,
            ..Default::default()
        };
    }

    let t0 = Instant::now();
    let max_dur = Duration::from_secs(max_secs.max(1));
    let mut resp = match agent
        .get(url)
        .header("User-Agent", UA)
        .header("Cache-Control", "no-cache")
        .header("Accept-Encoding", "identity")
        .header("Connection", "close")
        .call()
    {
        Ok(r) => r,
        Err(e) => {
            return SpeedSample {
                elapsed_ms: t0.elapsed().as_millis() as u64,
                checked_at,
                ok: false,
                error: format!("连接失败: {e}"),
                ..Default::default()
            };
        }
    };

    let code = resp.status().as_u16();
    if !(200..300).contains(&code) {
        return SpeedSample {
            elapsed_ms: t0.elapsed().as_millis() as u64,
            checked_at,
            ok: false,
            error: format!("HTTP {code}"),
            ..Default::default()
        };
    }

    let mut reader = resp.body_mut().as_reader();
    let mut buf = [0u8; READ_BUF_SIZE];
    let mut total_bytes: u64 = 0;
    let mut first_byte_at: Option<Instant> = None;
    let mut steady_start: Option<Instant> = None;
    let mut steady_bytes: u64 = 0;
    let mut read_err: Option<String> = None;

    while total_bytes < max_bytes {
        let now_inst = Instant::now();
        if let Some(fb) = first_byte_at {
            if now_inst.duration_since(fb) >= max_dur {
                break;
            }
        } else if now_inst.duration_since(t0) >= max_dur + Duration::from_secs(2) {
            read_err = Some("首包超时".into());
            break;
        }

        let remaining = (max_bytes - total_bytes) as usize;
        let to_read = remaining.min(buf.len());
        match reader.read(&mut buf[..to_read]) {
            Ok(0) => break,
            Ok(n) => {
                let tick = Instant::now();
                let fb = *first_byte_at.get_or_insert(tick);
                total_bytes += n as u64;
                if tick.duration_since(fb).as_millis() as u64 >= WARMUP_MS {
                    if steady_start.is_none() {
                        steady_start = Some(tick);
                    } else {
                        steady_bytes += n as u64;
                    }
                }
                if tick.duration_since(fb) >= max_dur {
                    break;
                }
            }
            Err(e) => {
                // 若已读到足够有效字节且临近限时，视为正常截断；否则记错
                if total_bytes < 64 * 1024 {
                    read_err = Some(format!("读取流失败: {e}"));
                }
                break;
            }
        }
    }

    let end_inst = Instant::now();
    let elapsed_ms = end_inst.duration_since(t0).as_millis() as u64;
    let Some(fb) = first_byte_at else {
        return SpeedSample {
            elapsed_ms,
            checked_at,
            ok: false,
            error: read_err.unwrap_or_else(|| "响应体为空".into()),
            ..Default::default()
        };
    };

    let ttfb_ms = fb.duration_since(t0).as_millis().min(u32::MAX as u128) as u32;
    if total_bytes == 0 {
        return SpeedSample {
            ttfb_ms,
            elapsed_ms,
            checked_at,
            ok: false,
            error: read_err.unwrap_or_else(|| "未收到数据".into()),
            ..Default::default()
        };
    }

    // 优先采用去掉 TCP 慢启动预热后的稳态窗口算速；高速节点瞬间拉满时回退全下载时长
    let raw_mbps = if let Some(ss) = steady_start {
        let s_dur = end_inst.duration_since(ss).as_secs_f64();
        if s_dur >= 0.30 && steady_bytes >= 64 * 1024 {
            (steady_bytes as f64 * 8.0) / (s_dur * 1_000_000.0)
        } else {
            let dl_dur = end_inst.duration_since(fb).as_secs_f64().max(0.05);
            (total_bytes as f64 * 8.0) / (dl_dur * 1_000_000.0)
        }
    } else {
        let dl_dur = end_inst.duration_since(fb).as_secs_f64().max(0.05);
        (total_bytes as f64 * 8.0) / (dl_dur * 1_000_000.0)
    };

    let rounded = (raw_mbps * 10.0).round() / 10.0;
    SpeedSample {
        speed_mbps: rounded.max(0.0),
        ttfb_ms,
        bytes: total_bytes,
        elapsed_ms,
        threads: 1,
        checked_at,
        ok: true,
        error: String::new(),
    }
}

/// 通过指定回环隔离槽执行多线程并发流式限流测速（全局时间 + 总字节双封顶，零落盘零堆累积）
pub fn measure_download_speed_multi(
    proxy_url: &str,
    url: &str,
    max_secs: u64,
    max_bytes: u64,
    threads: usize,
) -> SpeedSample {
    let threads = threads.clamp(1, 8);
    let checked_at = now_unix();
    if let Err(e) = validate_speedtest_url(url) {
        return SpeedSample {
            threads,
            checked_at,
            ok: false,
            error: e,
            ..Default::default()
        };
    }

    let max_secs_clamped = max_secs.max(1);
    let max_dur_ns = max_secs_clamped.saturating_mul(1_000_000_000);
    let warmup_ms = if max_secs_clamped <= 2 {
        WARMUP_MS
    } else {
        MULTI_WARMUP_MS
    };
    let warmup_ns = warmup_ms.saturating_mul(1_000_000);
    let connect_deadline_ns = max_dur_ns.saturating_add(3_000_000_000);

    let t0 = Instant::now();
    let total_bytes = AtomicU64::new(0);
    let steady_bytes = AtomicU64::new(0);
    let first_byte_ns = AtomicU64::new(0);
    let steady_start_ns = AtomicU64::new(0);
    let last_byte_ns = AtomicU64::new(0);
    let ok_streams = AtomicUsize::new(0);
    let first_err: Mutex<Option<String>> = Mutex::new(None);

    let record_err = |msg: String| {
        if let Ok(mut g) = first_err.lock() {
            if g.is_none() {
                *g = Some(msg);
            }
        }
    };

    std::thread::scope(|s| {
        for _ in 0..threads {
            let total_ref = &total_bytes;
            let steady_ref = &steady_bytes;
            let fb_ref = &first_byte_ns;
            let ss_ref = &steady_start_ns;
            let lb_ref = &last_byte_ns;
            let ok_ref = &ok_streams;
            let rec_err = &record_err;
            s.spawn(move || {
                let agent = match build_proxied_agent(proxy_url, max_secs_clamped + 6) {
                    Ok(a) => a,
                    Err(e) => {
                        rec_err(e);
                        return;
                    }
                };
                let mut buf = [0u8; READ_BUF_SIZE];
                for _round in 0..MAX_STREAM_ROUNDS {
                    if total_ref.load(Ordering::Relaxed) >= max_bytes {
                        break;
                    }
                    let now_ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                    let fb_now = fb_ref.load(Ordering::Relaxed);
                    if fb_now > 0 && now_ns >= fb_now.saturating_add(max_dur_ns) {
                        break;
                    }
                    if fb_now == 0 && now_ns >= connect_deadline_ns {
                        rec_err("首包超时".into());
                        break;
                    }

                    let mut resp = match agent
                        .get(url)
                        .header("User-Agent", UA)
                        .header("Cache-Control", "no-cache")
                        .header("Accept-Encoding", "identity")
                        .header("Connection", "close")
                        .call()
                    {
                        Ok(r) => r,
                        Err(e) => {
                            rec_err(format!("连接失败: {e}"));
                            break;
                        }
                    };
                    let code = resp.status().as_u16();
                    if !(200..300).contains(&code) {
                        rec_err(format!("HTTP {code}"));
                        break;
                    }

                    let mut reader = resp.body_mut().as_reader();
                    let mut stream_got_data = false;
                    let mut hit_eof = false;

                    loop {
                        let cur_total = total_ref.load(Ordering::Relaxed);
                        if cur_total >= max_bytes {
                            break;
                        }
                        let cur_ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                        let fb_cur = fb_ref.load(Ordering::Relaxed);
                        if fb_cur > 0 && cur_ns >= fb_cur.saturating_add(max_dur_ns) {
                            break;
                        }
                        if fb_cur == 0 && cur_ns >= connect_deadline_ns {
                            rec_err("首包超时".into());
                            break;
                        }

                        let remaining = (max_bytes - cur_total) as usize;
                        let to_read = remaining.min(buf.len());
                        match reader.read(&mut buf[..to_read]) {
                            Ok(0) => {
                                hit_eof = true;
                                break;
                            }
                            Ok(n) => {
                                let tick_ns = t0
                                    .elapsed()
                                    .as_nanos()
                                    .min(u64::MAX as u128)
                                    .max(1) as u64;
                                if !stream_got_data {
                                    stream_got_data = true;
                                    ok_ref.fetch_add(1, Ordering::Relaxed);
                                }
                                let _ = fb_ref.compare_exchange(
                                    0,
                                    tick_ns,
                                    Ordering::AcqRel,
                                    Ordering::Acquire,
                                );
                                lb_ref.fetch_max(tick_ns, Ordering::Relaxed);

                                // 精确截断总字节口径，避免多线程同时读完最后一块大幅超标
                                let prev = total_ref.fetch_add(n as u64, Ordering::Relaxed);
                                let accepted = if prev >= max_bytes {
                                    0
                                } else {
                                    (n as u64).min(max_bytes - prev)
                                };
                                if accepted == 0 {
                                    break;
                                }

                                let fb_val = fb_ref.load(Ordering::Acquire);
                                if fb_val > 0 && tick_ns >= fb_val.saturating_add(warmup_ns) {
                                    if ss_ref
                                        .compare_exchange(
                                            0,
                                            tick_ns,
                                            Ordering::AcqRel,
                                            Ordering::Acquire,
                                        )
                                        .is_err()
                                    {
                                        steady_ref.fetch_add(accepted, Ordering::Relaxed);
                                    }
                                }
                                if fb_val > 0 && tick_ns >= fb_val.saturating_add(max_dur_ns) {
                                    break;
                                }
                            }
                            Err(e) => {
                                if total_ref.load(Ordering::Relaxed) < 64 * 1024 {
                                    rec_err(format!("读取流失败: {e}"));
                                }
                                break;
                            }
                        }
                    }

                    // 仅当正常读完小文件 EOF 且剩余时间充足（>= 300ms）时继续下一轮流式拉取
                    if !hit_eof {
                        break;
                    }
                    let fb_after = fb_ref.load(Ordering::Relaxed);
                    let now_after = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                    if fb_after > 0
                        && now_after.saturating_add(300_000_000)
                            >= fb_after.saturating_add(max_dur_ns)
                    {
                        break;
                    }
                }
            });
        }
    });

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let total = total_bytes.load(Ordering::Relaxed).min(max_bytes);
    let fb_ns = first_byte_ns.load(Ordering::Relaxed);
    let err_msg = first_err
        .into_inner()
        .ok()
        .flatten()
        .unwrap_or_else(|| "响应体为空".into());

    if total == 0 || fb_ns == 0 || ok_streams.load(Ordering::Relaxed) == 0 {
        return SpeedSample {
            elapsed_ms,
            threads,
            checked_at,
            ok: false,
            error: err_msg,
            ..Default::default()
        };
    }

    let ttfb_ms = (fb_ns / 1_000_000).min(u32::MAX as u64) as u32;
    let end_ns = last_byte_ns
        .load(Ordering::Relaxed)
        .max(fb_ns.saturating_add(1));
    let ss_ns = steady_start_ns.load(Ordering::Relaxed);
    let steady = steady_bytes.load(Ordering::Relaxed);

    let raw_mbps = if ss_ns > 0 && end_ns > ss_ns {
        let s_dur = (end_ns - ss_ns) as f64 / 1_000_000_000.0;
        if s_dur >= 0.35 && steady >= 128 * 1024 {
            (steady as f64 * 8.0) / (s_dur * 1_000_000.0)
        } else {
            let dl_dur = ((end_ns - fb_ns) as f64 / 1_000_000_000.0).max(0.05);
            (total as f64 * 8.0) / (dl_dur * 1_000_000.0)
        }
    } else {
        let dl_dur = ((end_ns - fb_ns) as f64 / 1_000_000_000.0).max(0.05);
        (total as f64 * 8.0) / (dl_dur * 1_000_000.0)
    };

    let rounded = (raw_mbps * 10.0).round() / 10.0;
    SpeedSample {
        speed_mbps: rounded.max(0.0),
        ttfb_ms,
        bytes: total,
        elapsed_ms,
        threads,
        checked_at,
        ok: true,
        error: String::new(),
    }
}

pub fn speed_cache_key(profile: &str, node: &str) -> String {
    format!("{profile}::{node}")
}

pub fn load_speed_cache(paths: &Paths, cfg: &AppConfig, now: u64) -> HashMap<String, SpeedSample> {
    let Ok(raw) = fs::read_to_string(paths.speed_cache_file()) else {
        return HashMap::new();
    };
    let Ok(mut map) = serde_json::from_str::<HashMap<String, SpeedSample>>(&raw) else {
        return HashMap::new();
    };
    let cutoff = now.saturating_sub(cfg.cache_prune_secs());
    map.retain(|_, v| v.checked_at >= cutoff && v.ok);
    prune_speed_cache(&mut map, MAX_SPEED_CACHE_ENTRIES);
    map
}

pub fn save_speed_cache(paths: &Paths, map: &mut HashMap<String, SpeedSample>) -> Result<(), String> {
    prune_speed_cache(map, MAX_SPEED_CACHE_ENTRIES);
    let bytes =
        serde_json::to_vec(map).map_err(|e| format!("序列化速度缓存失败: {e}"))?;
    atomic_write(&paths.speed_cache_file(), &bytes)
}

pub fn prune_speed_cache(map: &mut HashMap<String, SpeedSample>, limit: usize) {
    if map.len() <= limit {
        return;
    }
    let mut entries: Vec<(String, u64)> = map
        .iter()
        .map(|(k, v)| (k.clone(), v.checked_at))
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1));
    let keep: HashSet<String> = entries.into_iter().take(limit).map(|(k, _)| k).collect();
    map.retain(|k, _| keep.contains(k));
}

/// 递归解析策略组当前实际落地的叶节点（例如 节点选择 -> 香港-自动 -> 🇭🇰 香港 01）
pub fn resolve_leaf_node(
    proxies_root: &JsonValue,
    start_group_or_node: &str,
) -> Option<(String, Vec<String>)> {
    let map = proxies_root.get("proxies")?.as_object()?;
    let mut cur = start_group_or_node.trim().to_string();
    if cur.is_empty() || !map.contains_key(&cur) {
        return None;
    }
    let mut chain = vec![cur.clone()];
    let mut seen = HashSet::new();
    seen.insert(cur.clone());

    for _ in 0..16 {
        let obj = map.get(&cur)?;
        let is_group = obj.get("all").is_some_and(|v| v.is_array());
        if !is_group {
            if cur == "DIRECT" || cur == "REJECT" {
                return None;
            }
            return Some((cur, chain));
        }
        let next = obj
            .get("now")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if !seen.insert(next.to_string()) {
            return None;
        }
        chain.push(next.to_string());
        cur = next.to_string();
    }
    None
}

/// 列出常用顶层策略组当前落地的出口节点，供 LuCI 下拉快速选择测速
pub fn discover_active_group_choices(proxies_root: &JsonValue) -> Vec<ActiveGroupChoice> {
    const CANDIDATE_GROUPS: &[&str] = &[
        "节点选择",
        "电报消息",
        "AI",
        "香港-自动",
        "新加坡-自动",
        "日本-自动",
        "美国-自动",
        "台湾-自动",
        "越南-自动",
        "美国-AI-自动",
        "日本-AI-自动",
        "新加坡-AI-自动",
    ];
    let mut out = Vec::new();
    for g in CANDIDATE_GROUPS {
        if let Some((leaf, chain)) = resolve_leaf_node(proxies_root, g) {
            out.push(ActiveGroupChoice {
                group: (*g).to_string(),
                node: leaf,
                chain,
            });
        }
    }
    out
}

pub fn read_speedtest_state(paths: &Paths) -> SpeedtestState {
    let mut st = fs::read_to_string(paths.speedtest_state_file())
        .ok()
        .and_then(|s| serde_json::from_str::<SpeedtestState>(&s).ok())
        .unwrap_or_default();
    if st.running && !paths.speedtest_lock_dir().exists() {
        st.running = false;
    }
    st
}

fn write_speedtest_state(paths: &Paths, state: &SpeedtestState) {
    if let Ok(bytes) = serde_json::to_vec(state) {
        let _ = atomic_write(&paths.speedtest_state_file(), &bytes);
    }
}

struct SpeedLock {
    dir: std::path::PathBuf,
}

impl SpeedLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        if fs::create_dir(dir).is_ok() {
            let _ = fs::write(dir.join("pid"), std::process::id().to_string());
            return Ok(Self {
                dir: dir.to_path_buf(),
            });
        }
        let pid_file = dir.join("pid");
        if let Ok(raw) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = raw.trim().parse::<u32>() {
                if !pid_exists(pid) {
                    let _ = fs::remove_dir_all(dir);
                    if fs::create_dir(dir).is_ok() {
                        let _ = fs::write(dir.join("pid"), std::process::id().to_string());
                        return Ok(Self {
                            dir: dir.to_path_buf(),
                        });
                    }
                }
            }
        }
        Err("已有手动测速任务正在执行中，请稍候".into())
    }
}

impl Drop for SpeedLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn pid_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(unix))]
fn pid_exists(_pid: u32) -> bool {
    true
}

/// 手动单节点 / 策略组当前出口测速（经隔离槽多线程执行，不干扰主网，自动回写速度缓存与看板）
pub fn run_manual_speedtest(
    paths: &Paths,
    target_group: Option<&str>,
    target_node: Option<&str>,
    secs_override: Option<u64>,
    mb_override: Option<u64>,
    threads_override: Option<usize>,
) -> Result<SpeedtestState, String> {
    if paths.lock_dir.exists() {
        return Err("节点质量检测任务正在运行，请等待完成后再测速".into());
    }
    let cfg = load_config(paths)?;
    let _lock = SpeedLock::acquire(&paths.speedtest_lock_dir())?;

    let started_at = format_timestamp_local();
    let req_target = target_node
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| target_group.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("节点选择")
        .to_string();

    let mut st = SpeedtestState {
        running: true,
        target: req_target.clone(),
        resolved_node: String::new(),
        chain: Vec::new(),
        profile: String::new(),
        started_at,
        finished_at: String::new(),
        result: None,
        error: String::new(),
    };
    write_speedtest_state(paths, &st);

    let run_res = (|| -> Result<(String, String, Vec<String>, SpeedSample), String> {
        let client = MihomoClient::from_openclash_uci()?;
        let proxies_root = client.fetch_proxies()?;
        let slots = client.discover_probe_slots(&proxies_root);
        let slot = slots
            .first()
            .ok_or_else(|| "当前 OpenClash 隔离探测槽未就绪，请先重载 OpenClash".to_string())?;

        let (leaf_node, chain) = if let Some(node_nm) = target_node.map(str::trim).filter(|s| !s.is_empty()) {
            let exists = proxies_root
                .get("proxies")
                .and_then(JsonValue::as_object)
                .is_some_and(|m| m.contains_key(node_nm));
            if !exists {
                return Err(format!("当前生效订阅中未找到节点「{node_nm}」"));
            }
            (node_nm.to_string(), vec![node_nm.to_string()])
        } else {
            let grp = target_group
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("节点选择");
            resolve_leaf_node(&proxies_root, grp)
                .ok_or_else(|| format!("无法从策略组「{grp}」解析出有效代理节点（可能当前为直连/拒绝）"))?
        };

        st.profile = client.profile_name.clone();
        st.resolved_node = leaf_node.clone();
        st.chain = chain.clone();
        write_speedtest_state(paths, &st);

        if !client.switch_group(&slot.group_name, &leaf_node) {
            return Err(format!("隔离槽切换至节点「{leaf_node}」失败"));
        }

        let max_secs = secs_override
            .unwrap_or(cfg.speedtest_manual_secs)
            .clamp(2, 15);
        let max_mb = mb_override
            .unwrap_or(cfg.speedtest_manual_mb)
            .clamp(2, 1000);
        let threads = threads_override
            .unwrap_or(cfg.speedtest_manual_threads)
            .clamp(1, 8);
        let max_bytes = max_mb * 1024 * 1024;
        let proxy_url = client.build_proxy_url(slot.port);
        let sample = measure_download_speed_multi(
            &proxy_url,
            &cfg.speedtest_url,
            max_secs,
            max_bytes,
            threads,
        );

        if sample.ok {
            let now = now_unix();
            let mut sc = load_speed_cache(paths, &cfg, now);
            sc.insert(speed_cache_key(&client.profile_name, &leaf_node), sample.clone());
            let _ = save_speed_cache(paths, &mut sc);

            // 若已有该订阅的排序结果文件，原地刷新对应行的实测速度便于看板立即展示
            if let Some(mut doc) = load_order(paths, &client.profile_name) {
                let mut touched = false;
                for row in &mut doc.summary {
                    if row.name == leaf_node {
                        row.speed_mbps = Some(sample.speed_mbps);
                        row.speed_ttfb_ms = Some(sample.ttfb_ms);
                        touched = true;
                    }
                }
                if touched {
                    if let Ok(bytes) = serde_json::to_vec(&doc) {
                        if bytes.len() <= crate::model::MAX_ORDER_BYTES {
                            let _ = atomic_write(&paths.order_file(&client.profile_name), &bytes);
                        }
                    }
                }
            }
        }

        rotate_and_append_log(
            &paths.log_file,
            cfg.max_log_bytes,
            &format!(
                "SPEEDTEST_MANUAL: profile={} target={} node={} threads={} ok={} speed={:.1}Mbps ttfb={}ms bytes={} elapsed={}ms err={}",
                client.profile_name,
                req_target,
                leaf_node,
                sample.threads,
                sample.ok,
                sample.speed_mbps,
                sample.ttfb_ms,
                sample.bytes,
                sample.elapsed_ms,
                sample.error
            ),
        );

        Ok((client.profile_name, leaf_node, chain, sample))
    })();

    st.running = false;
    st.finished_at = format_timestamp_local();
    match run_res {
        Ok((profile, node, chain, sample)) => {
            st.profile = profile;
            st.resolved_node = node;
            st.chain = chain;
            if !sample.ok {
                st.error = sample.error.clone();
            }
            st.result = Some(sample);
            write_speedtest_state(paths, &st);
            Ok(st)
        }
        Err(e) => {
            st.error = e.clone();
            write_speedtest_state(paths, &st);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn validates_speedtest_url_and_blocks_ssrf() {
        assert!(validate_speedtest_url(DEFAULT_SPEEDTEST_URL).is_ok());
        assert!(validate_speedtest_url("https://cachefly.cachefly.net/10mb.test").is_ok());
        assert!(validate_speedtest_url("http://1.1.1.1/test").is_ok());

        assert!(validate_speedtest_url("").is_err());
        assert!(validate_speedtest_url("ftp://example.com/file").is_err());
        assert!(validate_speedtest_url("https://user:pass@example.com/file").is_err());
        assert!(validate_speedtest_url("http://127.0.0.1:9090/proxies").is_err());
        assert!(validate_speedtest_url("http://localhost/test").is_err());
        assert!(validate_speedtest_url("http://192.168.1.1/test").is_err());
        assert!(validate_speedtest_url("http://10.0.0.1/test").is_err());
        assert!(validate_speedtest_url("http://100.64.0.1/test").is_err());
        assert!(validate_speedtest_url("http://[::1]/test").is_err());
        assert!(validate_speedtest_url("https://example.com/a b").is_err());
    }

    #[test]
    fn resolves_nested_proxy_group_chain_to_leaf_node() {
        let root = serde_json::json!({
            "proxies": {
                "节点选择": { "all": ["香港-自动", "新加坡-自动"], "now": "香港-自动" },
                "香港-自动": { "all": ["香港-主力", "备用-香港-自动"], "now": "香港-主力" },
                "香港-主力": { "all": ["HK-01", "HK-02"], "now": "HK-01" },
                "HK-01": { "type": "Shadowsocks" },
                "DIRECT": { "type": "Direct" },
                "循环组": { "all": ["循环组"], "now": "循环组" }
            }
        });
        let (leaf, chain) = resolve_leaf_node(&root, "节点选择").unwrap();
        assert_eq!(leaf, "HK-01");
        assert_eq!(chain, vec!["节点选择", "香港-自动", "香港-主力", "HK-01"]);

        assert!(resolve_leaf_node(&root, "循环组").is_none());
        assert!(resolve_leaf_node(&root, "DIRECT").is_none());
        assert!(resolve_leaf_node(&root, "不存在").is_none());
    }

    #[test]
    fn local_streaming_speedtest_respects_byte_cap() {
        // 使用本地环回模拟代理隧道 + 上游字节流，验证流式读取严格遵守 max_bytes 封顶
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut req_buf = [0u8; 2048];
                if let Ok(n) = sock.read(&mut req_buf) {
                    if req_buf[..n].starts_with(b"CONNECT ") {
                        let _ = sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                        let _ = sock.read(&mut req_buf);
                    }
                }
                let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 4194304\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(hdr.as_bytes());
                let chunk = vec![0x55u8; 32768];
                for _ in 0..128 {
                    if sock.write_all(&chunk).is_err() {
                        break;
                    }
                }
            }
        });

        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).unwrap();
        let agent = Agent::config_builder()
            .proxy(Some(proxy))
            .timeout_global(Some(Duration::from_secs(5)))
            .http_status_as_error(false)
            .build()
            .new_agent();

        // 目标为公网占位域名（经本地测试 HTTP 代理直回流，零外网依赖）
        let cap = 512 * 1024;
        let sample = measure_download_speed(&agent, "http://speed.example.com/test", 3, cap);
        let _ = server.join();
        assert!(sample.ok, "unexpected error: {}", sample.error);
        assert_eq!(sample.bytes, cap);
        assert_eq!(sample.threads, 1);
        assert!(sample.speed_mbps > 0.0);
    }

    #[test]
    fn local_multi_thread_speedtest_aggregates_parallel_streams_and_respects_cap() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = std::sync::Arc::new(AtomicUsize::new(0));
        let accepted_srv = accepted.clone();

        let server = thread::spawn(move || {
            let mut handles = Vec::new();
            for _ in 0..4 {
                if let Ok((mut sock, _)) = listener.accept() {
                    accepted_srv.fetch_add(1, Ordering::Relaxed);
                    handles.push(thread::spawn(move || {
                        let mut req_buf = [0u8; 2048];
                        if let Ok(n) = sock.read(&mut req_buf) {
                            if req_buf[..n].starts_with(b"CONNECT ") {
                                let _ = sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                                let _ = sock.read(&mut req_buf);
                            }
                        }
                        let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 2097152\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(hdr.as_bytes());
                        let chunk = vec![0x42u8; 32768];
                        for _ in 0..64 {
                            if sock.write_all(&chunk).is_err() {
                                break;
                            }
                        }
                    }));
                }
            }
            for h in handles {
                let _ = h.join();
            }
        });

        let proxy_url = format!("http://127.0.0.1:{port}");
        let cap = 1024 * 1024;
        let sample = measure_download_speed_multi(&proxy_url, "http://speed.example.com/test", 3, cap, 4);
        let _ = server.join();
        assert!(sample.ok, "unexpected error: {}", sample.error);
        assert_eq!(sample.threads, 4);
        assert_eq!(sample.bytes, cap);
        assert!(sample.speed_mbps > 0.0);
        assert!(accepted.load(Ordering::Relaxed) >= 2, "expected multiple parallel streams");
    }

    #[test]
    fn speed_cache_prunes_to_limit() {
        let mut map = HashMap::new();
        for i in 0..10u64 {
            map.insert(
                format!("p::n{i}"),
                SpeedSample {
                    speed_mbps: 50.0,
                    checked_at: 1000 + i,
                    ok: true,
                    ..Default::default()
                },
            );
        }
        prune_speed_cache(&mut map, 4);
        assert_eq!(map.len(), 4);
        assert!(map.contains_key("p::n9"));
        assert!(map.contains_key("p::n6"));
        assert!(!map.contains_key("p::n0"));
    }
}
