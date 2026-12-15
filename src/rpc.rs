use crate::config::{
    atomic_write, load_config, save_config, AppConfig, Paths, RegionStrategy, PROBE_BASE_PORT,
    PROBE_SLOTS,
};
use crate::mihomo::{active_profile_from_uci, clash_pid, is_loopback_port_open};
use crate::model::OrderDocument;
use crate::runner::read_state;
use crate::sandbox::{discover_available_profiles, validate_profile_name};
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
            "region_strategy": "latency_first",
            "region_delay_gap_ms": 50,
            "region_delay_ratio_pct": 180,
            "concurrency": 4,
            "min_valid_percent": 50,
            "auto_reload": true,
            "cron_all_profiles": false,
            "max_log_bytes": 1048576,
            "update_repo": "owner/repo"
        },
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
    let log_bytes = fs::metadata(&paths.log_file).map(|m| m.len()).unwrap_or(0);
    let cfg_ok = load_config(paths);
    let (enabled, cron_text, region_strategy, cfg_err) = match cfg_ok {
        Ok(c) => (
            c.enabled,
            if c.cron_enabled {
                format!("{:02}:{:02}", c.cron_hour, c.cron_minute)
            } else {
                "已关闭".into()
            },
            c.region_strategy.as_str().to_string(),
            String::new(),
        ),
        Err(e) => (false, "-".into(), RegionStrategy::default().as_str().to_string(), e),
    };

    let available_count = discover_available_profiles(paths, &active_profile).len();

    json!({
        "ok": true,
        "version": VERSION,
        "enabled": enabled,
        "cron": cron_text,
        "region_strategy": region_strategy,
        "config_error": cfg_err,
        "active_profile": active_profile,
        "available_profiles_count": available_count,
        "clash_running": !pid.is_empty(),
        "clash_pid": pid,
        "ready_slots": ready_slots,
        "cache_entries": cache_entries,
        "log_bytes": log_bytes,
        "state": state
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
                    "stats": doc.stats,
                    "ai": doc.ai,
                    "regions": doc.regions,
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
    if let Some(v) = args.get("region_strategy").and_then(JsonValue::as_str) {
        match RegionStrategy::parse(v) {
            Some(s) => cfg.region_strategy = s,
            None => {
                return json!({
                    "ok": false,
                    "error": format!("无效的普通地区组策略: {v}（可选 latency_first / balanced / purity_first）")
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

        let bad_ratio = rpc_set_config(&paths, &json!({"region_delay_ratio_pct": 100}));
        assert_eq!(bad_ratio["ok"], json!(false));

        let good = rpc_set_config(&paths, &json!({
            "cron_hour": 3,
            "cron_minute": 45,
            "concurrency": 4,
            "cron_all_profiles": true,
            "region_strategy": "balanced",
            "region_delay_gap_ms": 60,
            "region_delay_ratio_pct": 200
        }));
        assert_eq!(good["ok"], json!(true));
        let loaded = rpc_get_config(&paths);
        assert_eq!(loaded["config"]["cron_hour"], json!(3));
        assert_eq!(loaded["config"]["cron_minute"], json!(45));
        assert_eq!(loaded["config"]["cron_all_profiles"], json!(true));
        assert_eq!(loaded["config"]["region_strategy"], json!("balanced"));
        assert_eq!(loaded["config"]["region_delay_gap_ms"], json!(60));
        assert_eq!(loaded["config"]["region_delay_ratio_pct"], json!(200));

        let bad_trig = rpc_trigger(&paths, &json!({"profile": "../bad"}));
        assert_eq!(bad_trig["ok"], json!(false));
        let _ = fs::remove_dir_all(&tmp);
    }
}
