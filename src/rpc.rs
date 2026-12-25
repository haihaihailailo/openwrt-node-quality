use crate::config::{
    atomic_write, load_config, save_config, AiStrategy, AppConfig, Paths, RegionStrategy,
    PROBE_BASE_PORT, PROBE_SLOTS,
};
use crate::mihomo::{active_profile_from_uci, clash_pid, is_loopback_port_open, MihomoClient};
use crate::model::OrderDocument;
use crate::runner::read_state;
use crate::sandbox::{discover_available_profiles, validate_profile_name};
use crate::speedtest::{discover_active_group_choices, read_speedtest_state};
use crate::updater::{
    check_github_release, detect_opkg_arch, read_update_state, DEFAULT_UPDATE_LOCK,
    DEFAULT_UPDATE_REPO,
};
use serde_json::{json, Value as JsonValue};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

const CRON_FILE: &str = "/etc/crontabs/root";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn sync_crontab(cfg: &AppConfig) -> Result<(), String> {
    let cron_path = Path::new(CRON_FILE);
    let existing = fs::read_to_string(cron_path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|l| !l.contains("node-quality"))
        .map(ToString::to_string)
        .collect();

    if cfg.enabled && cfg.cron_enabled {
        let extra = if cfg.cron_all_profiles { " --all" } else { "" };
        lines.push(format!(
            "{} {} * * * /usr/bin/node-quality run{} >/dev/null 2>&1",
            cfg.cron_minute, cfg.cron_hour, extra
        ));
    }

    let mut content = lines.join("\n");
    if !content.ends_with('\n') {
        content.push('\n');
    }
    atomic_write(cron_path, content.as_bytes())?;
    let _ = Command::new("/etc/init.d/cron")
        .arg("reload")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(())
}

pub fn handle_rpc_list() {
    let schema = json!({
        "status": {},
        "orders": {},
        "trigger": {
            "force_refresh": true,
            "no_reload": true,
            "force_reload": true,
            "profile": "name",
            "all_profiles": true
        },
        "log": {
            "lines": 200
        },
        "get_config": {},
        "set_config": {
            "enabled": true,
            "cron_enabled": true,
            "cron_hour": 4,
            "cron_minute": 30,
            "cache_ttl_hours": 72,
            "cache_prune_days": 7,
            "max_cache_entries": 2000,
            "delay_penalty_ms": 1500,
            "region_strategy": "weighted_fallback",
            "response_target": "google",
            "ai_strategy": "purity_balanced",
            "region_delay_gap_ms": 50,
            "region_delay_ratio_pct": 180,
            "speedtest_enabled": true,
            "speedtest_url": "https://speed.cloudflare.com/__down?bytes=50000000",
            "speedtest_top_k": 3,
            "speedtest_threads": 2,
            "speedtest_max_secs": 3,
            "speedtest_max_mb": 25,
            "speedtest_manual_threads": 4,
            "speedtest_manual_secs": 5,
            "speedtest_manual_mb": 200,
            "speed_cache_ttl_hours": 24,
            "weight_purity": 25,
            "weight_delay": 35,
            "weight_speed": 40,
            "sticky_score_margin": 5,
            "speed_min_mbps": 15,
            "concurrency": 4,
            "min_valid_percent": 50,
            "auto_reload": true,
            "cron_all_profiles": false,
            "max_log_bytes": 1048576,
            "update_repo": "owner/repo"
        },
        "speedtest": {
            "group": "节点选择",
            "node": "",
            "secs": 5,
            "mb": 200,
            "threads": 4
        },
        "speedtest_status": {},
        "check_update": {},
        "update_status": {},
        "apply_update": {
            "force": true
        }
    });
    println!("{schema}");
}

pub fn handle_rpc_call(method: &str, paths: &Paths) {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let args: JsonValue = if input.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&input).unwrap_or_else(|_| json!({}))
    };

    let resp = match method {
        "status" => rpc_status(paths),
        "orders" => rpc_orders(paths),
        "trigger" => rpc_trigger(paths, &args),
        "log" => rpc_log(paths, &args),
        "get_config" => rpc_get_config(paths),
        "set_config" => rpc_set_config(paths, &args),
        "speedtest" => rpc_speedtest(paths, &args),
        "speedtest_status" => rpc_speedtest_status(paths),
        "check_update" => rpc_check_update(paths),
        "update_status" => rpc_update_status(),
        "apply_update" => rpc_apply_update(&args),
        _ => json!({ "ok": false, "error": format!("未知方法: {method}") }),
    };
    println!("{resp}");
}

pub fn build_status_json(paths: &Paths) -> JsonValue {
    let state = read_state(paths);
    let active_profile = active_profile_from_uci().unwrap_or_default();
    let pid = clash_pid().unwrap_or_default();
    let ready_slots = (0..PROBE_SLOTS)
        .filter(|&i| is_loopback_port_open(PROBE_BASE_PORT + i as u16))
        .count();

    let cache_entries = fs::read_to_string(paths.cache_file())
        .ok()
        .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
        .and_then(|v| v.as_object().map(|m| m.len()))
        .unwrap_or(0);
    let speed_cache_entries = fs::read_to_string(paths.speed_cache_file())
        .ok()
        .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
        .and_then(|v| v.as_object().map(|m| m.len()))
        .unwrap_or(0);
    let speedtest_state = read_speedtest_state(paths);
    let log_bytes = fs::metadata(&paths.log_file).map(|m| m.len()).unwrap_or(0);
    let cfg_ok = load_config(paths);
    let (enabled, cron_text, region_strategy, ai_strategy, speedtest_enabled, cfg_err) = match cfg_ok {
        Ok(c) => (
            c.enabled,
            if c.cron_enabled {
                format!("{:02}:{:02}", c.cron_hour, c.cron_minute)
            } else {
                "已关闭".into()
            },
            c.region_strategy.as_str().to_string(),
            c.ai_strategy.as_str().to_string(),
            c.speedtest_enabled,
            String::new(),
        ),
        Err(e) => (
            false,
            "-".into(),
            RegionStrategy::default().as_str().to_string(),
            AiStrategy::default().as_str().to_string(),
            true,
            e,
        ),
    };

    let available_count = discover_available_profiles(paths, &active_profile).len();

    json!({
        "ok": true,
        "version": VERSION,
        "enabled": enabled,
        "cron": cron_text,
        "region_strategy": region_strategy,
        "ai_strategy": ai_strategy,
        "speedtest_enabled": speedtest_enabled,
        "config_error": cfg_err,
        "active_profile": active_profile,
        "available_profiles_count": available_count,
        "clash_running": !pid.is_empty(),
        "clash_pid": pid,
        "ready_slots": ready_slots,
        "cache_entries": cache_entries,
        "speed_cache_entries": speed_cache_entries,
        "log_bytes": log_bytes,
        "state": state,
        "speedtest": speedtest_state
    })
}

fn rpc_status(paths: &Paths) -> JsonValue {
    build_status_json(paths)
}

fn rpc_orders(paths: &Paths) -> JsonValue {
    let mut profiles: BTreeMap<String, JsonValue> = BTreeMap::new();
    let orders_dir = paths.orders_dir();
    if let Ok(rd) = fs::read_dir(&orders_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&p) else {
                continue;
            };
            let Ok(doc) = serde_json::from_str::<OrderDocument>(&raw) else {
                continue;
            };
            let name = if doc.profile.is_empty() {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string()
            } else {
                doc.profile.clone()
            };
            // 仅返回严格白名单可视化字段（无任何敏感凭据）
            profiles.insert(
                name,
                json!({
                    "profile": doc.profile,
                    "updated_at": doc.updated_at,
                    "region_strategy": doc.region_strategy,
                    "ai_strategy": doc.ai_strategy,
                    "stats": doc.stats,
                    "ai": doc.ai,
                    "regions": doc.regions,
                    "region_orders": doc.region_orders,
                    "summary": doc.summary
                }),
            );
        }
    }

    let active = active_profile_from_uci().unwrap_or_default();
    let available = discover_available_profiles(paths, &active);

    json!({
        "ok": true,
        "active_profile": active,
        "available_profiles": available,
        "profiles": profiles
    })
}

fn rpc_trigger(paths: &Paths, args: &JsonValue) -> JsonValue {
    let st = read_state(paths);
    if st.running || paths.lock_dir.exists() {
        return json!({
            "ok": true,
            "started": false,
            "message": "已有检测任务正在运行中"
        });
    }

    let force_refresh = args
        .get("force_refresh")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let no_reload = args
        .get("no_reload")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let force_reload = args
        .get("force_reload")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let all_profiles = args
        .get("all_profiles")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let target_profile = args
        .get("profile")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let active = active_profile_from_uci().unwrap_or_default();
    if let Some(ref p) = target_profile {
        if let Err(e) = validate_profile_name(p) {
            return json!({ "ok": false, "started": false, "error": e });
        }
        let available = discover_available_profiles(paths, &active);
        let known = (!active.is_empty() && p == &active) || available.iter().any(|x| &x.name == p);
        if !known {
            return json!({
                "ok": false,
                "started": false,
                "error": format!("未找到可检测的订阅「{p}」")
            });
        }
    }

    // 通过安全位置参数传递，严禁拼接任何用户字符串进入 shell 命令
    let mut spawn_args: Vec<String> = vec![
        "-c".into(),
        "nohup \"$@\" >/dev/null 2>&1 &".into(),
        "_".into(),
        "/usr/bin/node-quality".into(),
        "run".into(),
    ];
    if all_profiles {
        spawn_args.push("--all".into());
    } else if let Some(ref p) = target_profile {
        spawn_args.push("--profile".into());
        spawn_args.push(p.clone());
    }
    if force_refresh {
        spawn_args.push("--force-refresh".into());
    }
    if no_reload {
        spawn_args.push("--no-reload".into());
    }
    if force_reload {
        spawn_args.push("--force-reload".into());
    }

    let msg = if all_profiles {
        if force_refresh {
            "已启动全部订阅强制刷新任务（非当前订阅自动走隔离沙盒，主网零中断）".to_string()
        } else {
            "已启动全部订阅质量检测任务（非当前订阅自动走隔离沙盒，主网零中断）".to_string()
        }
    } else if let Some(ref p) = target_profile {
        let sandbox_hint = if !active.is_empty() && p != &active {
            "（隔离沙盒，不影响当前上网）"
        } else {
            ""
        };
        if force_refresh {
            format!("已启动订阅「{p}」强制刷新任务{sandbox_hint}")
        } else {
            format!("已启动订阅「{p}」检测任务{sandbox_hint}")
        }
    } else if force_refresh {
        "已启动强制刷新任务".to_string()
    } else {
        "已启动节点质量检测任务".to_string()
    };

    match Command::new("/bin/sh")
        .args(&spawn_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => json!({
            "ok": true,
            "started": true,
            "message": msg
        }),
        Err(e) => json!({
            "ok": false,
            "started": false,
            "error": format!("启动检测任务失败: {e}")
        }),
    }
}

fn rpc_log(paths: &Paths, args: &JsonValue) -> JsonValue {
    let limit = args
        .get("lines")
        .and_then(JsonValue::as_u64)
        .unwrap_or(150)
        .clamp(10, 500) as usize;
    let raw = fs::read_to_string(&paths.log_file).unwrap_or_default();
    let all_lines: Vec<&str> = raw.lines().collect();
    let start = all_lines.len().saturating_sub(limit);
    let content = all_lines[start..].join("\n");
    json!({
        "ok": true,
        "total_lines": all_lines.len(),
        "content": content
    })
}

fn rpc_get_config(paths: &Paths) -> JsonValue {
    match load_config(paths) {
        Ok(cfg) => json!({ "ok": true, "config": cfg }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

fn rpc_set_config(paths: &Paths, args: &JsonValue) -> JsonValue {
    let mut cfg = match load_config(paths) {
        Ok(c) => c,
        Err(_) => AppConfig::default(),
    };
    if let Some(v) = args.get("enabled").and_then(JsonValue::as_bool) {
        cfg.enabled = v;
    }
    if let Some(v) = args.get("cron_enabled").and_then(JsonValue::as_bool) {
        cfg.cron_enabled = v;
    }
    if let Some(v) = args.get("cron_hour").and_then(JsonValue::as_u64) {
        cfg.cron_hour = v.min(255) as u8;
    }
    if let Some(v) = args.get("cron_minute").and_then(JsonValue::as_u64) {
        cfg.cron_minute = v.min(255) as u8;
    }
    if let Some(v) = args.get("cache_ttl_hours").and_then(JsonValue::as_u64) {
        cfg.cache_ttl_hours = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("cache_prune_days").and_then(JsonValue::as_u64) {
        cfg.cache_prune_days = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("max_cache_entries").and_then(JsonValue::as_u64) {
        cfg.max_cache_entries = v as usize;
    }
    if let Some(v) = args.get("delay_penalty_ms").and_then(JsonValue::as_u64) {
        cfg.delay_penalty_ms = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("response_target") {
        let Ok(target) = serde_json::from_value(v.clone()) else {
            return json!({"ok": false, "error": "网页响应目标只允许 google、cloudflare 或 off"});
        };
        cfg.response_target = target;
    }
    if let Some(v) = args.get("region_strategy").and_then(JsonValue::as_str) {
        match RegionStrategy::parse(v) {
            Some(s) => cfg.region_strategy = s,
            None => {
                return json!({
                    "ok": false,
                    "error": format!("无效的普通地区组策略: {v}（可选 weighted_fallback / latency_first / balanced / purity_first）")
                });
            }
        }
    }
    if let Some(v) = args.get("ai_strategy").and_then(JsonValue::as_str) {
        match AiStrategy::parse(v) {
            Some(s) => cfg.ai_strategy = s,
            None => {
                return json!({
                    "ok": false,
                    "error": format!("无效的 AI 自动组策略: {v}（可选 purity_balanced / purity_strict / weighted）")
                });
            }
        }
    }
    if let Some(v) = args.get("region_delay_gap_ms").and_then(JsonValue::as_u64) {
        cfg.region_delay_gap_ms = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("region_delay_ratio_pct").and_then(JsonValue::as_u64) {
        cfg.region_delay_ratio_pct = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("speedtest_enabled").and_then(JsonValue::as_bool) {
        cfg.speedtest_enabled = v;
    }
    if let Some(v) = args.get("speedtest_url").and_then(JsonValue::as_str) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            cfg.speedtest_url = trimmed.to_string();
        }
    }
    if let Some(v) = args.get("speedtest_top_k").and_then(JsonValue::as_u64) {
        cfg.speedtest_top_k = v as usize;
    }
    if let Some(v) = args.get("speedtest_threads").and_then(JsonValue::as_u64) {
        cfg.speedtest_threads = v as usize;
    }
    if let Some(v) = args.get("speedtest_max_secs").and_then(JsonValue::as_u64) {
        cfg.speedtest_max_secs = v;
    }
    if let Some(v) = args.get("speedtest_max_mb").and_then(JsonValue::as_u64) {
        cfg.speedtest_max_mb = v;
    }
    if let Some(v) = args.get("speedtest_manual_threads").and_then(JsonValue::as_u64) {
        cfg.speedtest_manual_threads = v as usize;
    }
    if let Some(v) = args.get("speedtest_manual_secs").and_then(JsonValue::as_u64) {
        cfg.speedtest_manual_secs = v;
    }
    if let Some(v) = args.get("speedtest_manual_mb").and_then(JsonValue::as_u64) {
        cfg.speedtest_manual_mb = v;
    }
    if let Some(v) = args.get("speed_cache_ttl_hours").and_then(JsonValue::as_u64) {
        cfg.speed_cache_ttl_hours = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("weight_purity").and_then(JsonValue::as_u64) {
        cfg.weight_purity = v.min(255) as u8;
    }
    if let Some(v) = args.get("weight_delay").and_then(JsonValue::as_u64) {
        cfg.weight_delay = v.min(255) as u8;
    }
    if let Some(v) = args.get("weight_speed").and_then(JsonValue::as_u64) {
        cfg.weight_speed = v.min(255) as u8;
    }
    if let Some(v) = args.get("sticky_score_margin").and_then(JsonValue::as_u64) {
        cfg.sticky_score_margin = v.min(255) as u8;
    }
    if let Some(v) = args.get("speed_min_mbps").and_then(JsonValue::as_u64) {
        cfg.speed_min_mbps = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = args.get("concurrency").and_then(JsonValue::as_u64) {
        cfg.concurrency = v as usize;
    }
    if let Some(v) = args.get("min_valid_percent").and_then(JsonValue::as_u64) {
        cfg.min_valid_percent = v.min(255) as u8;
    }
    if let Some(v) = args.get("auto_reload").and_then(JsonValue::as_bool) {
        cfg.auto_reload = v;
    }
    if let Some(v) = args.get("cron_all_profiles").and_then(JsonValue::as_bool) {
        cfg.cron_all_profiles = v;
    }
    if let Some(v) = args.get("max_log_bytes").and_then(JsonValue::as_u64) {
        cfg.max_log_bytes = v;
    }
    if let Some(v) = args.get("update_repo").and_then(JsonValue::as_str) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            cfg.update_repo = trimmed.to_string();
        }
    }

    if let Err(e) = save_config(paths, &cfg) {
        return json!({ "ok": false, "error": e });
    }
    let cron_warn = sync_crontab(&cfg).err().unwrap_or_default();
    json!({
        "ok": true,
        "config": cfg,
        "cron_warning": cron_warn
    })
}

fn validate_target_label(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() > 256 {
        return Err(format!("{label}名称长度不得超过 256 字符"));
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(format!("{label}名称包含非法控制字符"));
    }
    Ok(trimmed.to_string())
}

fn rpc_speedtest_status(paths: &Paths) -> JsonValue {
    let st = read_speedtest_state(paths);
    let active_choices = MihomoClient::from_openclash_uci()
        .ok()
        .and_then(|c| c.fetch_proxies().ok())
        .map(|root| discover_active_group_choices(&root))
        .unwrap_or_default();
    json!({
        "ok": true,
        "speedtest": st,
        "active_choices": active_choices
    })
}

fn rpc_speedtest(paths: &Paths, args: &JsonValue) -> JsonValue {
    let run_st = read_state(paths);
    if run_st.running || paths.lock_dir.exists() {
        return json!({
            "ok": true,
            "started": false,
            "message": "节点质量检测任务正在运行中，请等待完成后再测速"
        });
    }
    let sp_st = read_speedtest_state(paths);
    if sp_st.running || paths.speedtest_lock_dir().exists() {
        return json!({
            "ok": true,
            "started": false,
            "message": "已有手动测速任务正在执行中，请稍候"
        });
    }

    let node = match args.get("node").and_then(JsonValue::as_str) {
        Some(v) if !v.trim().is_empty() => match validate_target_label(v, "节点") {
            Ok(s) => Some(s),
            Err(e) => return json!({ "ok": false, "started": false, "error": e }),
        },
        _ => None,
    };
    let group = match args.get("group").and_then(JsonValue::as_str) {
        Some(v) if !v.trim().is_empty() => match validate_target_label(v, "策略组") {
            Ok(s) => Some(s),
            Err(e) => return json!({ "ok": false, "started": false, "error": e }),
        },
        _ => None,
    };
    let secs = args
        .get("secs")
        .and_then(JsonValue::as_u64)
        .filter(|&v| v > 0)
        .map(|v| v.clamp(2, 15));
    let mb = args
        .get("mb")
        .and_then(JsonValue::as_u64)
        .filter(|&v| v > 0)
        .map(|v| v.clamp(2, 1000));
    let threads = args
        .get("threads")
        .and_then(JsonValue::as_u64)
        .filter(|&v| v > 0)
        .map(|v| (v as usize).clamp(1, 8));

    // 通过安全位置参数传递，严禁拼接任何用户字符串进入 shell 命令
    let mut spawn_args: Vec<String> = vec![
        "-c".into(),
        "nohup \"$@\" >/dev/null 2>&1 &".into(),
        "_".into(),
        "/usr/bin/node-quality".into(),
        "speedtest".into(),
    ];
    let display_target = if let Some(ref n) = node {
        spawn_args.push("--node".into());
        spawn_args.push(n.clone());
        format!("节点「{n}」")
    } else {
        let g = group.as_deref().unwrap_or("节点选择").to_string();
        spawn_args.push("--group".into());
        spawn_args.push(g.clone());
        format!("策略组「{g}」当前出口")
    };
    if let Some(s) = secs {
        spawn_args.push("--secs".into());
        spawn_args.push(s.to_string());
    }
    if let Some(m) = mb {
        spawn_args.push("--mb".into());
        spawn_args.push(m.to_string());
    }
    if let Some(t) = threads {
        spawn_args.push("--threads".into());
        spawn_args.push(t.to_string());
    }

    match Command::new("/bin/sh")
        .args(&spawn_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => json!({
            "ok": true,
            "started": true,
            "message": format!("已启动{display_target}测速（隔离探测槽执行，不影响当前上网）")
        }),
        Err(e) => json!({
            "ok": false,
            "started": false,
            "error": format!("启动测速任务失败: {e}")
        }),
    }
}

fn rpc_check_update(paths: &Paths) -> JsonValue {
    let repo = load_config(paths)
        .map(|c| c.update_repo)
        .unwrap_or_else(|_| DEFAULT_UPDATE_REPO.to_string());
    let arch = detect_opkg_arch();
    let res = check_github_release(&repo, &arch);
    serde_json::to_value(&res).unwrap_or_else(|_| json!({ "ok": false, "error": "序列化失败" }))
}

fn rpc_update_status() -> JsonValue {
    let st = read_update_state();
    json!({
        "ok": true,
        "version": VERSION,
        "update": st
    })
}

fn rpc_apply_update(args: &JsonValue) -> JsonValue {
    let st = read_update_state();
    if st.running || Path::new(DEFAULT_UPDATE_LOCK).exists() {
        return json!({
            "ok": true,
            "started": false,
            "message": "已有更新任务正在执行中"
        });
    }
    let force = args.get("force").and_then(JsonValue::as_bool).unwrap_or(false);
    let cmd_str = if force {
        "nohup /usr/bin/node-quality update --apply --force >/dev/null 2>&1 &"
    } else {
        "nohup /usr/bin/node-quality update --apply >/dev/null 2>&1 &"
    };
    // 脱离 rpcd 进程组后台运行，防止 opkg postinst 重载 rpcd 时中断更新
    match Command::new("/bin/sh")
        .args(["-c", cmd_str])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => json!({
            "ok": true,
            "started": true,
            "message": "已启动 GitHub 在线更新任务"
        }),
        Err(e) => json!({
            "ok": false,
            "started": false,
            "error": format!("启动更新任务失败: {e}")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::now_unix;

    #[test]
    fn rpc_get_and_set_config_validates_and_persists() {
        let tmp = std::env::temp_dir().join(format!("nq_rpc_test_{}", now_unix()));
        let paths = Paths {
            base_dir: tmp.clone(),
            log_file: tmp.join("t.log"),
            lock_dir: tmp.join("t.lock"),
            state_file: tmp.join("state.json"),
            oc_config_dir: tmp.join("oc_cfg"),
        };
        let bad = rpc_set_config(&paths, &json!({"cron_hour": 99}));
        assert_eq!(bad["ok"], json!(false));

        let bad_strat = rpc_set_config(&paths, &json!({"region_strategy": "turbo"}));
        assert_eq!(bad_strat["ok"], json!(false));

        let bad_ai = rpc_set_config(&paths, &json!({"ai_strategy": "random"}));
        assert_eq!(bad_ai["ok"], json!(false));

        let bad_ratio = rpc_set_config(&paths, &json!({"region_delay_ratio_pct": 100}));
        assert_eq!(bad_ratio["ok"], json!(false));

        let bad_url = rpc_set_config(&paths, &json!({"speedtest_url": "http://127.0.0.1:9090/test"}));
        assert_eq!(bad_url["ok"], json!(false));

        let bad_weights = rpc_set_config(&paths, &json!({
            "weight_purity": 0,
            "weight_delay": 0,
            "weight_speed": 0
        }));
        assert_eq!(bad_weights["ok"], json!(false));

        let good = rpc_set_config(&paths, &json!({
            "cron_hour": 3,
            "cron_minute": 45,
            "concurrency": 4,
            "cron_all_profiles": true,
            "region_strategy": "weighted_fallback",
            "ai_strategy": "weighted",
            "response_target": "cloudflare",
            "region_delay_gap_ms": 60,
            "region_delay_ratio_pct": 200,
            "speedtest_enabled": true,
            "speedtest_top_k": 4,
            "speedtest_threads": 2,
            "speedtest_max_secs": 4,
            "speedtest_max_mb": 30,
            "speedtest_manual_threads": 4,
            "speedtest_manual_secs": 6,
            "speedtest_manual_mb": 250,
            "speed_cache_ttl_hours": 12,
            "weight_purity": 20,
            "weight_delay": 30,
            "weight_speed": 50,
            "sticky_score_margin": 6,
            "speed_min_mbps": 20
        }));
        assert_eq!(good["ok"], json!(true));
        let loaded = rpc_get_config(&paths);
        assert_eq!(loaded["config"]["cron_hour"], json!(3));
        assert_eq!(loaded["config"]["cron_minute"], json!(45));
        assert_eq!(loaded["config"]["cron_all_profiles"], json!(true));
        assert_eq!(loaded["config"]["region_strategy"], json!("weighted_fallback"));
        assert_eq!(loaded["config"]["ai_strategy"], json!("weighted"));
        assert_eq!(loaded["config"]["response_target"], json!("cloudflare"));
        for target in [json!("http://localhost"), json!("other"), json!(1), JsonValue::Null] {
            let bad = rpc_set_config(&paths, &json!({"response_target": target}));
            assert_eq!(bad["ok"], json!(false));
        }
        assert_eq!(rpc_get_config(&paths)["config"]["response_target"], json!("cloudflare"));
        assert_eq!(loaded["config"]["region_delay_gap_ms"], json!(60));
        assert_eq!(loaded["config"]["region_delay_ratio_pct"], json!(200));
        assert_eq!(loaded["config"]["speedtest_top_k"], json!(4));
        assert_eq!(loaded["config"]["speedtest_threads"], json!(2));
        assert_eq!(loaded["config"]["speedtest_max_secs"], json!(4));
        assert_eq!(loaded["config"]["speedtest_max_mb"], json!(30));
        assert_eq!(loaded["config"]["speedtest_manual_threads"], json!(4));
        assert_eq!(loaded["config"]["speedtest_manual_mb"], json!(250));
        assert_eq!(loaded["config"]["weight_purity"], json!(20));
        assert_eq!(loaded["config"]["weight_delay"], json!(30));
        assert_eq!(loaded["config"]["weight_speed"], json!(50));
        assert_eq!(loaded["config"]["sticky_score_margin"], json!(6));
        assert_eq!(loaded["config"]["speed_min_mbps"], json!(20));

        let bad_trig = rpc_trigger(&paths, &json!({"profile": "../bad"}));
        assert_eq!(bad_trig["ok"], json!(false));

        let bad_sp = rpc_speedtest(&paths, &json!({"node": "bad\nnode"}));
        assert_eq!(bad_sp["ok"], json!(false));
        let _ = fs::remove_dir_all(&tmp);
    }
}
