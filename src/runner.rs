use crate::config::{
    atomic_write, format_timestamp_local, load_config, now_unix, rotate_and_append_log, AppConfig,
    Paths,
};
use crate::hook::load_order;
use crate::mihomo::{MihomoClient, ProbeSlot};
use crate::model::{build_order_document, IpQuality, OrderDocument, ProbeResult, RunState};
use crate::quality::{build_proxied_agent, probe_exit_ip, query_ip_quality_multi_source};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const GEN204_URL: &str = "https://www.gstatic.com/generate_204";
const OPENAI_URL: &str = "https://auth.openai.com/favicon.ico";

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub no_reload: bool,
    pub force_refresh: bool,
    pub force_reload: bool,
}

struct RunLock {
    dir: std::path::PathBuf,
}

impl RunLock {
    fn acquire(dir: &Path) -> Result<Self, String> {
        if fs::create_dir(dir).is_ok() {
            let _ = fs::write(dir.join("pid"), std::process::id().to_string());
            return Ok(Self {
                dir: dir.to_path_buf(),
            });
        }
        // 仅当锁内 PID 确已不存在时才清理僵尸锁，绝不抢占正在运行的任务
        let pid_file = dir.join("pid");
        if let Ok(raw) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = raw.trim().parse::<u32>() {
                if !process_exists(pid) {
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
        Err("已有检测任务正在运行，本次自动跳过".into())
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(unix))]
fn process_exists(_pid: u32) -> bool {
    true
}

pub fn read_state(paths: &Paths) -> RunState {
    let mut st = fs::read_to_string(&paths.state_file)
        .ok()
        .and_then(|s| serde_json::from_str::<RunState>(&s).ok())
        .unwrap_or_default();
    // 若锁已不存在但状态残留在 running=true，修正为 idle
    if st.running && !paths.lock_dir.exists() {
        st.running = false;
        st.stage = "idle".into();
    }
    st
}

fn write_state(paths: &Paths, state: &RunState) {
    if let Ok(bytes) = serde_json::to_vec(state) {
        let _ = atomic_write(&paths.state_file, &bytes);
    }
}

pub fn load_ip_cache(paths: &Paths, cfg: &AppConfig, now: u64) -> HashMap<String, IpQuality> {
    let Ok(raw) = fs::read_to_string(paths.cache_file()) else {
        return HashMap::new();
    };
    let Ok(mut map) = serde_json::from_str::<HashMap<String, IpQuality>>(&raw) else {
        return HashMap::new();
    };
    let cutoff = now.saturating_sub(cfg.cache_prune_secs());
    map.retain(|_, v| v.checked_at >= cutoff);
    prune_cache_to_limit(&mut map, cfg.max_cache_entries);
    map
}

pub fn prune_cache_to_limit(map: &mut HashMap<String, IpQuality>, limit: usize) {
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

pub fn run_once(paths: &Paths, opts: &RunOptions) -> Result<(), String> {
    let cfg = load_config(paths)?;
    let _lock = RunLock::acquire(&paths.lock_dir)?;
    let t0 = Instant::now();
    let started_at = format_timestamp_local();

    let mut state = RunState {
        running: true,
        stage: "discovering".into(),
        profile: String::new(),
        done: 0,
        total: 0,
        started_at: started_at.clone(),
        finished_at: String::new(),
        last_result: String::new(),
        last_error: String::new(),
    };
    write_state(paths, &state);

    let res = run_pipeline(paths, &cfg, opts, &mut state, t0);
    state.running = false;
    state.finished_at = format_timestamp_local();
    match &res {
        Ok(msg) => {
            state.stage = "idle".into();
            state.last_result = msg.clone();
            state.last_error.clear();
        }
        Err(err) => {
            state.stage = "error".into();
            state.last_error = err.clone();
            rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, &format!("ERROR: {err}"));
        }
    }
    write_state(paths, &state);
    res.map(|_| ())
}

fn run_pipeline(
    paths: &Paths,
    cfg: &AppConfig,
    opts: &RunOptions,
    state: &mut RunState,
    t0: Instant,
) -> Result<String, String> {
    let log = |msg: &str| rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, msg);

    let client = MihomoClient::from_openclash_uci()?;
    let profile = client.profile_name.clone();
    state.profile = profile.clone();
    write_state(paths, state);

    log(&format!(
        "START: profile={} no_reload={} force_refresh={} concurrency={}",
        profile, opts.no_reload, opts.force_refresh, cfg.concurrency
    ));

    let proxies_root = client.fetch_proxies()?;
    let slots = client.discover_probe_slots(&proxies_root);
    if slots.is_empty() {
        return Err("隔离回环探测入站未就绪（请先重启一次 OpenClash 使钩子生效）".into());
    }

    let nodes = client.discover_target_nodes(&proxies_root);
    if nodes.is_empty() {
        let msg = format!("SKIP: 订阅 {profile} 在目标 6 地区无正式节点");
        log(&msg);
        return Ok(msg);
    }

    let mut uniq_nodes: Vec<String> = Vec::new();
    let mut seen_nodes = HashSet::new();
    let mut manual_groups: Vec<String> = Vec::new();
    let mut ai_manual_groups: Vec<String> = Vec::new();
    let mut seen_mg = HashSet::new();
    let mut seen_ai_mg = HashSet::new();

    for n in &nodes {
        if seen_nodes.insert(n.name.clone()) {
            uniq_nodes.push(n.name.clone());
        }
        if seen_mg.insert(n.manual_group.clone()) {
            manual_groups.push(n.manual_group.clone());
        }
        if n.ai_group.is_some() && seen_ai_mg.insert(n.manual_group.clone()) {
            ai_manual_groups.push(n.manual_group.clone());
        }
    }

    let worker_count = cfg.concurrency.min(slots.len()).max(1);
    log(&format!(
        "DISCOVERED: nodes={} slots={} workers={}",
        uniq_nodes.len(),
        slots.len(),
        worker_count
    ));

    // Phase 1: 并发批量测常规 204 延迟与美/日/新 OpenAI 延迟
    state.stage = "delay".into();
    state.done = 0;
    state.total = manual_groups.len() + ai_manual_groups.len();
    write_state(paths, state);

    let delays_204: Mutex<HashMap<String, u32>> = Mutex::new(HashMap::new());
    let delays_ai: Mutex<HashMap<String, u32>> = Mutex::new(HashMap::new());
    let done_cnt = AtomicUsize::new(0);

    std::thread::scope(|s| {
        for mg in &manual_groups {
            let c = &client;
            let d204 = &delays_204;
            let dc = &done_cnt;
            s.spawn(move || {
                let m = c.group_delay(mg, GEN204_URL, None, 5000);
                if let Ok(mut guard) = d204.lock() {
                    guard.extend(m);
                }
                dc.fetch_add(1, Ordering::Relaxed);
            });
        }
        for mg in &ai_manual_groups {
            let c = &client;
            let dai = &delays_ai;
            let dc = &done_cnt;
            s.spawn(move || {
                let m = c.group_delay(mg, OPENAI_URL, Some(200), 5000);
                if let Ok(mut guard) = dai.lock() {
                    guard.extend(m);
                }
                dc.fetch_add(1, Ordering::Relaxed);
            });
        }
    });

    let d204_map = delays_204.into_inner().unwrap_or_default();
    let dai_map = delays_ai.into_inner().unwrap_or_default();
    log(&format!(
        "BATCH_DELAY: gen204={} openai={} elapsed={}ms",
        d204_map.len(),
        dai_map.len(),
        t0.elapsed().as_millis()
    ));

    // Phase 2: 多槽并发探测实时出口 IP
    state.stage = "probe_ip".into();
    state.done = 0;
    state.total = uniq_nodes.len();
    write_state(paths, state);

    let queue_idx = AtomicUsize::new(0);
    let probes_map: Mutex<HashMap<String, ProbeResult>> = Mutex::new(HashMap::new());
    let state_lock = Mutex::new(state.clone());

    std::thread::scope(|s| {
        for slot in slots.iter().take(worker_count) {
            let c = &client;
            let nodes_ref = &uniq_nodes;
            let qidx = &queue_idx;
            let pmap = &probes_map;
            let d204 = &d204_map;
            let dai = &dai_map;
            let st_mtx = &state_lock;
            let slot_cloned: ProbeSlot = slot.clone();
            s.spawn(move || {
                let proxy_url = c.build_proxy_url(slot_cloned.port);
                let Ok(agent) = build_proxied_agent(&proxy_url, 5) else {
                    return;
                };
                loop {
                    let i = qidx.fetch_add(1, Ordering::Relaxed);
                    if i >= nodes_ref.len() {
                        break;
                    }
                    let name = &nodes_ref[i];
                    c.switch_group(&slot_cloned.group_name, name);
                    let exit = probe_exit_ip(&agent);
                    let mut delay = d204.get(name).copied();
                    if delay.is_none() && exit.is_some() {
                        delay = c.single_node_delay(name, GEN204_URL, 4000);
                    }
                    let ai_delay = dai.get(name).copied();
                    let pr = ProbeResult {
                        name: name.clone(),
                        ip: exit.as_ref().map(|e| e.ip.clone()),
                        cc: exit.as_ref().map(|e| e.cc.clone()).unwrap_or_default(),
                        aso: exit.as_ref().map(|e| e.aso.clone()).unwrap_or_default(),
                        delay,
                        ai_delay,
                    };
                    if let Ok(mut g) = pmap.lock() {
                        g.insert(name.clone(), pr);
                    }
                    if let Ok(mut st) = st_mtx.lock() {
                        st.done += 1;
                        if st.done % 4 == 0 || st.done == st.total {
                            write_state(paths, &st);
                        }
                    }
                }
            });
        }
    });

    *state = state_lock.into_inner().unwrap_or_else(|_| state.clone());
    let probes = probes_map.into_inner().unwrap_or_default();

    // 整理唯一出口 IP -> 代表节点，以及备用健康节点列表
    let mut ip_to_node: Vec<(String, String)> = Vec::new();
    let mut seen_ips = HashSet::new();
    let mut healthy_nodes: Vec<(u32, String)> = Vec::new();

    for name in &uniq_nodes {
        if let Some(p) = probes.get(name) {
            if let Some(ip) = &p.ip {
                if seen_ips.insert(ip.clone()) {
                    ip_to_node.push((ip.clone(), name.clone()));
                }
                if let Some(d) = p.delay.filter(|&x| x > 0) {
                    healthy_nodes.push((d, name.clone()));
                }
            }
        }
    }
    healthy_nodes.sort_by_key(|(d, _)| *d);
    let alt_nodes: Vec<String> = healthy_nodes.into_iter().take(12).map(|(_, n)| n).collect();
    let with_ip_cnt = probes.values().filter(|p| p.ip.is_some()).count();
    log(&format!(
        "PHASE1: nodes={} with_ip={} unique_ips={} elapsed={}ms",
        uniq_nodes.len(),
        with_ip_cnt,
        ip_to_node.len(),
        t0.elapsed().as_millis()
    ));

    // Phase 3: 72h IP 共享缓存 + 多槽并发 6 源质量检测（纯 Rust rustls TLS 1.3）
    let now = now_unix();
    let mut cache = load_ip_cache(paths, cfg, now);
    let mut to_query: Vec<(String, String)> = Vec::new();
    let mut cache_hits = 0usize;

    for (ip, own_node) in ip_to_node {
        let hit = if opts.force_refresh {
            false
        } else if let Some(entry) = cache.get(&ip) {
            !entry.ip_type.is_empty()
                && entry.ip_type != "unknown"
                && now.saturating_sub(entry.checked_at) < cfg.cache_ttl_secs()
        } else {
            false
        };
        if hit {
            cache_hits += 1;
        } else {
            to_query.push((ip, own_node));
        }
    }

    state.stage = "query_quality".into();
    state.done = 0;
    state.total = to_query.len();
    write_state(paths, state);

    let q_idx = AtomicUsize::new(0);
    let alt_rr = AtomicUsize::new(0);
    let api_fail_cnt = AtomicUsize::new(0);
    let updates: Mutex<Vec<IpQuality>> = Mutex::new(Vec::new());
    let state_lock2 = Mutex::new(state.clone());

    if !to_query.is_empty() {
        std::thread::scope(|s| {
            for slot in slots.iter().take(worker_count) {
                let c = &client;
                let items = &to_query;
                let alts = &alt_nodes;
                let qi = &q_idx;
                let arr = &alt_rr;
                let fails = &api_fail_cnt;
                let upd = &updates;
                let st_mtx = &state_lock2;
                let slot_cloned = slot.clone();
                s.spawn(move || {
                    let proxy_url = c.build_proxy_url(slot_cloned.port);
                    let Ok(agent) = build_proxied_agent(&proxy_url, 7) else {
                        return;
                    };
                    loop {
                        let i = qi.fetch_add(1, Ordering::Relaxed);
                        if i >= items.len() {
                            break;
                        }
                        let (ip, own_node) = &items[i];
                        c.switch_group(&slot_cloned.group_name, own_node);
                        let ans = query_ip_quality_multi_source(&agent, ip, || {
                            if alts.is_empty() {
                                return false;
                            }
                            for _ in 0..alts.len() {
                                let idx = arr.fetch_add(1, Ordering::Relaxed) % alts.len();
                                let cand = &alts[idx];
                                if cand != own_node {
                                    return c.switch_group(&slot_cloned.group_name, cand);
                                }
                            }
                            false
                        });
                        if let Some(mut q) = ans {
                            q.checked_at = now;
                            if let Ok(mut g) = upd.lock() {
                                g.push(q);
                            }
                        } else {
                            fails.fetch_add(1, Ordering::Relaxed);
                        }
                        if let Ok(mut st) = st_mtx.lock() {
                            st.done += 1;
                            if st.done % 2 == 0 || st.done == st.total {
                                write_state(paths, &st);
                            }
                        }
                    }
                });
            }
        });
    }

    *state = state_lock2.into_inner().unwrap_or_else(|_| state.clone());
    let queried = to_query.len();
    let api_fail = api_fail_cnt.load(Ordering::Relaxed);
    for q in updates.into_inner().unwrap_or_default() {
        cache.insert(q.ip.clone(), q);
    }
    prune_cache_to_limit(&mut cache, cfg.max_cache_entries);
    if let Ok(bytes) = serde_json::to_vec(&cache) {
        atomic_write(&paths.cache_file(), &bytes)?;
    }

    log(&format!(
        "PHASE2: cache_hits={} queried={} api_fail={} elapsed={}ms",
        cache_hits,
        queried,
        api_fail,
        t0.elapsed().as_millis()
    ));

    // Phase 4: 评分、有效率保底、AI 粘性防震荡指纹
    state.stage = "scoring".into();
    write_state(paths, state);

    let prev_order: Option<OrderDocument> = load_order(paths, &profile);
    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let new_order = build_order_document(
        &profile,
        format_timestamp_local(),
        &nodes,
        &probes,
        &cache,
        prev_order.as_ref(),
        cfg.delay_penalty_ms,
        elapsed_ms,
        cache_hits,
        queried,
        api_fail,
    );

    let valid_q = new_order.stats.valid_quality;
    let total_q = new_order.stats.total;
    log(&format!("SCORED: valid_quality={valid_q}/{total_q}"));

    if total_q > 0 && (valid_q * 100 / total_q) < usize::from(cfg.min_valid_percent) {
        return Err(format!(
            "有效质量率过低 ({valid_q}/{total_q} < {}%)，已保留原排序不做覆盖",
            cfg.min_valid_percent
        ));
    }

    let changed = match &prev_order {
        Some(po) => po.fingerprint != new_order.fingerprint,
        None => true,
    };

    let order_bytes =
        serde_json::to_vec_pretty(&new_order).map_err(|e| format!("序列化排序结果失败: {e}"))?;
    let target_order = paths.order_file(&profile);
    atomic_write(&target_order, &order_bytes)?;
    log(&format!(
        "ORDER_SAVED: {} changed={} total_elapsed={}ms",
        target_order.display(),
        changed,
        t0.elapsed().as_millis()
    ));

    if opts.no_reload || !cfg.auto_reload {
        let msg = format!(
            "完成 ({valid_q}/{total_q}, 用时 {:.1}s, 未触发重启)",
            (t0.elapsed().as_millis() as f64) / 1000.0
        );
        log(&format!("DONE: {msg}"));
        return Ok(msg);
    }

    if changed || opts.force_reload {
        state.stage = "reloading".into();
        write_state(paths, state);
        log("RELOADING: 排序有变更，清除 OpenClash 快速启动缓存并重启生效...");
        let _ = fs::remove_file("/tmp/openclash.change");
        let status = Command::new("/etc/init.d/openclash")
            .arg("restart")
            .status()
            .map_err(|e| format!("重启 OpenClash 失败: {e}"))?;
        if !status.success() {
            return Err(format!("OpenClash 重启返回非零退出码: {status}"));
        }
        let msg = format!(
            "完成并已重载生效 ({valid_q}/{total_q}, 用时 {:.1}s)",
            (t0.elapsed().as_millis() as f64) / 1000.0
        );
        log(&format!("RELOADED: {msg}"));
        Ok(msg)
    } else {
        let msg = format!(
            "完成，指纹无变化零重启 ({valid_q}/{total_q}, 命中缓存 {cache_hits}, 用时 {:.1}s)",
            (t0.elapsed().as_millis() as f64) / 1000.0
        );
        log(&format!("DONE: fingerprint unchanged, zero restart ({msg})"));
        Ok(msg)
    }
}
