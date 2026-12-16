use crate::config::{
    atomic_write, format_timestamp_local, load_config, now_unix, rotate_and_append_log, AppConfig,
    Paths,
};
use crate::hook::load_order;
use crate::mihomo::{active_profile_from_uci, MihomoClient, ProbeSlot};
use crate::model::{
    build_order_document, select_speedtest_finalists, DiscoveredNode, IpQuality, OrderDocument,
    ProbeResult, RunState, ScoringPolicy, SpeedRunStats,
};
use crate::quality::{build_proxied_agent, probe_exit_ip, query_ip_quality_multi_source};
use crate::sandbox::{
    discover_available_profiles, resolve_profile_config_path, validate_profile_name,
    SandboxInstance,
};
use crate::speedtest::{
    load_speed_cache, measure_download_speed, save_speed_cache, speed_cache_key, SpeedSample,
};
use serde_json::Value as JsonValue;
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
    pub profile: Option<String>,
    pub all_profiles: bool,
    pub no_reload: bool,
    pub force_refresh: bool,
    pub force_reload: bool,
}

struct SingleOutcome {
    profile: String,
    mode: String,
    valid_q: usize,
    total_q: usize,
    cache_hits: usize,
    changed: bool,
    is_active: bool,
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
        profile: opts.profile.clone().unwrap_or_default(),
        mode: String::new(),
        batch_index: 0,
        batch_total: 0,
        done: 0,
        total: 0,
        started_at: started_at.clone(),
        finished_at: String::new(),
        last_result: String::new(),
        last_error: String::new(),
    };
    write_state(paths, &state);

    let res = run_orchestrator(paths, &cfg, opts, &mut state, t0);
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

fn run_orchestrator(
    paths: &Paths,
    cfg: &AppConfig,
    opts: &RunOptions,
    state: &mut RunState,
    t0: Instant,
) -> Result<String, String> {
    let log = |msg: &str| rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, msg);
    let active_profile = active_profile_from_uci().unwrap_or_default();

    let targets: Vec<String> = if opts.all_profiles {
        let found: Vec<String> = discover_available_profiles(paths, &active_profile)
            .into_iter()
            .map(|p| p.name)
            .collect();
        if !found.is_empty() {
            found
        } else if !active_profile.is_empty() {
            vec![active_profile.clone()]
        } else {
            return Err("未在 /etc/openclash/config/ 中发现任何可检测订阅".into());
        }
    } else if let Some(ref p) = opts.profile {
        let p = p.trim();
        validate_profile_name(p)?;
        vec![p.to_string()]
    } else if !active_profile.is_empty() {
        vec![active_profile.clone()]
    } else {
        return Err("未找到当前激活的 OpenClash 订阅（且未指定 --profile）".into());
    };

    state.batch_total = targets.len();
    write_state(paths, state);

    let is_batch = targets.len() > 1;
    let mut outcomes: Vec<SingleOutcome> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut active_changed = false;
    let mut active_tested = false;

    for (idx, target) in targets.iter().enumerate() {
        state.batch_index = idx + 1;
        state.profile = target.clone();
        state.done = 0;
        state.total = 0;
        write_state(paths, state);

        let is_active = !active_profile.is_empty() && target == &active_profile;
        let step_res = execute_one_profile(paths, cfg, opts, target, is_active, state);
        match step_res {
            Ok(outcome) => {
                if outcome.is_active {
                    active_tested = true;
                    if outcome.changed {
                        active_changed = true;
                    }
                }
                outcomes.push(outcome);
            }
            Err(err) => {
                log(&format!("PROFILE_ERROR: profile={target} err={err}"));
                if !is_batch {
                    return Err(err);
                }
                errors.push(format!("{target}: {err}"));
            }
        }
    }

    if outcomes.is_empty() {
        return Err(format!("全部订阅检测均失败: {}", errors.join("; ")));
    }

    let total_sec = (t0.elapsed().as_millis() as f64) / 1000.0;

    // 仅当本次测到了当前激活订阅，且排序指纹变化（或 --force-reload）且允许重载时才重载 OpenClash
    let should_reload =
        active_tested && !opts.no_reload && cfg.auto_reload && (active_changed || opts.force_reload);

    if should_reload {
        state.stage = "reloading".into();
        write_state(paths, state);
        log("RELOADING: 当前激活订阅排序有变更，清除 OpenClash 快速启动缓存并重启生效...");
        let _ = fs::remove_file("/tmp/openclash.change");
        let status = Command::new("/etc/init.d/openclash")
            .arg("restart")
            .status()
            .map_err(|e| format!("重启 OpenClash 失败: {e}"))?;
        if !status.success() {
            return Err(format!("OpenClash 重启返回非零退出码: {status}"));
        }
    }

    if !is_batch {
        let o = &outcomes[0];
        let msg = if o.mode == "sandbox" {
            format!(
                "沙盒检测完成 {} ({}/{}, 命中缓存 {}, 用时 {:.1}s, 主网零中断)",
                o.profile, o.valid_q, o.total_q, o.cache_hits, total_sec
            )
        } else if should_reload {
            format!(
                "完成并已重载生效 {} ({}/{}, 用时 {:.1}s)",
                o.profile, o.valid_q, o.total_q, total_sec
            )
        } else if opts.no_reload || !cfg.auto_reload {
            format!(
                "完成 {} ({}/{}, 用时 {:.1}s, 未触发重启)",
                o.profile, o.valid_q, o.total_q, total_sec
            )
        } else {
            format!(
                "完成，指纹无变化零重启 ({}/{}, 命中缓存 {}, 用时 {:.1}s)",
                o.valid_q, o.total_q, o.cache_hits, total_sec
            )
        };
        log(&format!("DONE: {msg}"));
        Ok(msg)
    } else {
        let ok_cnt = outcomes.len();
        let tot_cnt = targets.len();
        let sum_valid: usize = outcomes.iter().map(|o| o.valid_q).sum();
        let sum_nodes: usize = outcomes.iter().map(|o| o.total_q).sum();
        let reload_note = if should_reload {
            "，已重载当前订阅"
        } else {
            "，主网零中断"
        };
        let err_note = if errors.is_empty() {
            String::new()
        } else {
            format!("，跳过 {} 项({})", errors.len(), errors.join("; "))
        };
        let msg = format!(
            "多订阅检测完成 {ok_cnt}/{tot_cnt} (共 {sum_valid}/{sum_nodes} 有效, 用时 {total_sec:.1}s{reload_note}{err_note})"
        );
        log(&format!("DONE_BATCH: {msg}"));
        Ok(msg)
    }
}

fn execute_one_profile(
    paths: &Paths,
    cfg: &AppConfig,
    opts: &RunOptions,
    target_profile: &str,
    is_active: bool,
    state: &mut RunState,
) -> Result<SingleOutcome, String> {
    let log = |msg: &str| rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, msg);

    // 优先为当前激活订阅使用现网 4 槽热通道；若非当前订阅（或现网未就绪），自动启隔离沙盒
    if is_active {
        if let Ok(client) = MihomoClient::from_openclash_uci() {
            if let Ok(proxies_root) = client.fetch_proxies() {
                let slots = client.discover_probe_slots(&proxies_root);
                if !slots.is_empty() {
                    state.mode = "live".into();
                    write_state(paths, state);
                    let nodes = client.discover_target_nodes(&proxies_root);
                    if nodes.is_empty() {
                        return Err(format!("当前订阅 {target_profile} 未发现任何可测正式节点"));
                    }
                    return run_with_client(
                        paths,
                        cfg,
                        opts,
                        &client,
                        Some(&proxies_root),
                        &nodes,
                        &slots,
                        true,
                        "live",
                        state,
                    );
                }
            }
        }
        log(&format!(
            "FALLBACK_SANDBOX: 订阅 {target_profile} 现网探测槽未就绪，自动降级至隔离沙盒模式"
        ));
    }

    state.mode = "sandbox".into();
    state.stage = "starting_sandbox".into();
    write_state(paths, state);

    let cfg_file = resolve_profile_config_path(paths, target_profile)?;
    log(&format!(
        "SANDBOX_START: profile={} file={}",
        target_profile,
        cfg_file.display()
    ));

    let (_sandbox, client, nodes, slots) =
        SandboxInstance::start(paths, target_profile, &cfg_file, cfg.concurrency)?;
    let outcome = run_with_client(
        paths,
        cfg,
        opts,
        &client,
        None,
        &nodes,
        &slots,
        is_active,
        "sandbox",
        state,
    );
    // _sandbox 在此处自动 Drop：kill 临时内核并清理 /tmp/nq-sandbox-*
    outcome
}

#[allow(clippy::too_many_arguments)]
fn run_with_client(
    paths: &Paths,
    cfg: &AppConfig,
    opts: &RunOptions,
    client: &MihomoClient,
    proxies_root: Option<&JsonValue>,
    nodes: &[DiscoveredNode],
    slots: &[ProbeSlot],
    is_active: bool,
    mode: &str,
    state: &mut RunState,
) -> Result<SingleOutcome, String> {
    let t0 = Instant::now();
    let log = |msg: &str| rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, msg);
    let profile = &client.profile_name;

    log(&format!(
        "START: profile={} mode={} region_strategy={} no_reload={} force_refresh={} concurrency={}",
        profile,
        mode,
        cfg.region_strategy.as_str(),
        opts.no_reload,
        opts.force_refresh,
        cfg.concurrency
    ));

    let existing_groups: Option<&serde_json::Map<String, JsonValue>> =
        proxies_root.and_then(|r| r.get("proxies")).and_then(JsonValue::as_object);

    let mut uniq_nodes: Vec<String> = Vec::new();
    let mut seen_nodes = HashSet::new();
    let mut manual_groups: Vec<String> = Vec::new();
    let mut ai_manual_groups: Vec<String> = Vec::new();
    let mut seen_mg = HashSet::new();
    let mut seen_ai_mg = HashSet::new();

    for n in nodes {
        if seen_nodes.insert(n.name.clone()) {
            uniq_nodes.push(n.name.clone());
        }
        // 在现网模式下仅对真实存在于 Mihomo 的手动组做批量 delay；沙盒模式下所有 manual_group 均已自动创建
        let group_exists = existing_groups
            .map(|m| m.contains_key(&n.manual_group))
            .unwrap_or(true);
        if group_exists && seen_mg.insert(n.manual_group.clone()) {
            manual_groups.push(n.manual_group.clone());
        }
        if group_exists && n.ai_group.is_some() && seen_ai_mg.insert(n.manual_group.clone()) {
            ai_manual_groups.push(n.manual_group.clone());
        }
    }

    let worker_count = cfg.concurrency.min(slots.len()).max(1);
    log(&format!(
        "DISCOVERED: profile={} mode={} nodes={} slots={} workers={}",
        profile,
        mode,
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
            let c = client;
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
            let c = client;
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
        "BATCH_DELAY: profile={} gen204={} openai={} elapsed={}ms",
        profile,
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
            let c = client;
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
                        ..Default::default()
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
    let mut probes = probes_map.into_inner().unwrap_or_default();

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
        "PHASE1: profile={} nodes={} with_ip={} unique_ips={} elapsed={}ms",
        profile,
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
                let c = client;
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
        "PHASE2: profile={} cache_hits={} queried={} api_fail={} elapsed={}ms",
        profile,
        cache_hits,
        queried,
        api_fail,
        t0.elapsed().as_millis()
    ));

    // Phase 3.5: 决赛圈 Top-K 限流下载测速（4 槽并发、流式时间/字节双封顶 + 速度缓存复用）
    let prev_order: Option<OrderDocument> = load_order(paths, profile);
    let policy = ScoringPolicy {
        delay_penalty_ms: cfg.delay_penalty_ms,
        region_strategy: cfg.region_strategy,
        region_delay_gap_ms: cfg.region_delay_gap_ms,
        region_delay_ratio_pct: cfg.region_delay_ratio_pct,
        weight_purity: cfg.weight_purity,
        weight_delay: cfg.weight_delay,
        weight_speed: cfg.weight_speed,
        sticky_score_margin: cfg.sticky_score_margin,
        speed_min_mbps: cfg.speed_min_mbps,
        speedtest_enabled: cfg.speedtest_enabled,
        speedtest_top_k: cfg.speedtest_top_k,
    };

    let mut speed_stats = SpeedRunStats::default();
    let speed_now = now_unix();
    let mut speed_cache = load_speed_cache(paths, cfg, speed_now);
    let speed_ttl = cfg.speed_cache_ttl_secs();

    // 非强制刷新时，先为所有持有未过期速度缓存的节点（含此前手动测速结果）回填历史实测速度
    if !opts.force_refresh {
        for (nm, pr) in probes.iter_mut() {
            let key = speed_cache_key(profile, nm);
            if let Some(sample) = speed_cache.get(&key) {
                if sample.ok && speed_now.saturating_sub(sample.checked_at) < speed_ttl {
                    pr.speed_mbps = Some(sample.speed_mbps);
                    pr.speed_ttfb_ms = Some(sample.ttfb_ms);
                    pr.speed_tested = true;
                }
            }
        }
    }

    if cfg.speedtest_enabled {
        let finalists =
            select_speedtest_finalists(nodes, &probes, &cache, prev_order.as_ref(), policy);
        let mut to_speedtest: Vec<String> = Vec::new();
        for nm in &finalists {
            let key = speed_cache_key(profile, nm);
            let hit = if opts.force_refresh {
                false
            } else if let Some(sample) = speed_cache.get(&key) {
                sample.ok && speed_now.saturating_sub(sample.checked_at) < speed_ttl
            } else {
                false
            };
            if hit {
                speed_stats.speed_cache_hits += 1;
            } else {
                to_speedtest.push(nm.clone());
            }
        }

        if !to_speedtest.is_empty() {
            state.stage = "speedtest".into();
            state.done = 0;
            state.total = to_speedtest.len();
            write_state(paths, state);

            let sp_idx = AtomicUsize::new(0);
            let sp_results: Mutex<Vec<(String, SpeedSample)>> = Mutex::new(Vec::new());
            let state_lock3 = Mutex::new(state.clone());
            let max_secs = cfg.speedtest_max_secs;
            let max_bytes = cfg.speedtest_max_mb * 1024 * 1024;
            let sp_url = cfg.speedtest_url.as_str();

            std::thread::scope(|s| {
                for slot in slots.iter().take(worker_count) {
                    let c = client;
                    let items = &to_speedtest;
                    let idx_ref = &sp_idx;
                    let res_mtx = &sp_results;
                    let st_mtx = &state_lock3;
                    let slot_cloned = slot.clone();
                    s.spawn(move || {
                        let proxy_url = c.build_proxy_url(slot_cloned.port);
                        let Ok(agent) = build_proxied_agent(&proxy_url, max_secs + 6) else {
                            return;
                        };
                        loop {
                            let i = idx_ref.fetch_add(1, Ordering::Relaxed);
                            if i >= items.len() {
                                break;
                            }
                            let nm = &items[i];
                            let sample = if c.switch_group(&slot_cloned.group_name, nm) {
                                measure_download_speed(&agent, sp_url, max_secs, max_bytes)
                            } else {
                                SpeedSample {
                                    checked_at: now_unix(),
                                    ok: false,
                                    error: "隔离槽切换节点失败".into(),
                                    ..Default::default()
                                }
                            };
                            if let Ok(mut g) = res_mtx.lock() {
                                g.push((nm.clone(), sample));
                            }
                            if let Ok(mut st) = st_mtx.lock() {
                                st.done += 1;
                                write_state(paths, &st);
                            }
                        }
                    });
                }
            });

            *state = state_lock3.into_inner().unwrap_or_else(|_| state.clone());
            let mut ok_cnt = 0usize;
            for (nm, sample) in sp_results.into_inner().unwrap_or_default() {
                speed_stats.speed_tested += 1;
                speed_stats.speed_bytes = speed_stats.speed_bytes.saturating_add(sample.bytes);
                if let Some(pr) = probes.get_mut(&nm) {
                    pr.speed_tested = true;
                    if sample.ok {
                        ok_cnt += 1;
                        pr.speed_mbps = Some(sample.speed_mbps);
                        pr.speed_ttfb_ms = Some(sample.ttfb_ms);
                    } else {
                        pr.speed_mbps = None;
                        pr.speed_ttfb_ms = None;
                    }
                }
                if sample.ok {
                    speed_cache.insert(speed_cache_key(profile, &nm), sample);
                }
            }
            if let Err(e) = save_speed_cache(paths, &mut speed_cache) {
                log(&format!("SPEED_CACHE_WARN: profile={profile} err={e}"));
            }
            log(&format!(
                "PHASE3_SPEED: profile={} finalists={} cached={} tested={} ok={} bytes={} elapsed={}ms",
                profile,
                finalists.len(),
                speed_stats.speed_cache_hits,
                speed_stats.speed_tested,
                ok_cnt,
                speed_stats.speed_bytes,
                t0.elapsed().as_millis()
            ));
        } else if !finalists.is_empty() {
            log(&format!(
                "PHASE3_SPEED: profile={} finalists={} cached={} tested=0 bytes=0 elapsed={}ms",
                profile,
                finalists.len(),
                speed_stats.speed_cache_hits,
                t0.elapsed().as_millis()
            ));
        }
    }

    // Phase 4: 三维综合评分、有效率保底、冠军防震荡粘性与指纹比对
    state.stage = "scoring".into();
    write_state(paths, state);

    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let new_order = build_order_document(
        profile,
        format_timestamp_local(),
        nodes,
        &probes,
        &cache,
        prev_order.as_ref(),
        policy,
        elapsed_ms,
        cache_hits,
        queried,
        api_fail,
        speed_stats,
    );

    let valid_q = new_order.stats.valid_quality;
    let total_q = new_order.stats.total;
    log(&format!("SCORED: profile={profile} valid_quality={valid_q}/{total_q}"));

    // 首次无历史排序时也允许低有效率保存诊断看板；已有历史排序时严格保底防误覆盖
    if prev_order.is_some()
        && total_q > 0
        && (valid_q * 100 / total_q) < usize::from(cfg.min_valid_percent)
    {
        return Err(format!(
            "订阅 {profile} 有效质量率过低 ({valid_q}/{total_q} < {}%)，已保留原排序不做覆盖",
            cfg.min_valid_percent
        ));
    }

    let changed = match &prev_order {
        Some(po) => po.fingerprint != new_order.fingerprint,
        None => true,
    };

    let order_bytes =
        serde_json::to_vec_pretty(&new_order).map_err(|e| format!("序列化排序结果失败: {e}"))?;
    let target_order = paths.order_file(profile);
    atomic_write(&target_order, &order_bytes)?;
    log(&format!(
        "ORDER_SAVED: {} mode={} changed={} total_elapsed={}ms",
        target_order.display(),
        mode,
        changed,
        t0.elapsed().as_millis()
    ));

    Ok(SingleOutcome {
        profile: profile.clone(),
        mode: mode.to_string(),
        valid_q,
        total_q,
        cache_hits,
        changed,
        is_active,
    })
}
