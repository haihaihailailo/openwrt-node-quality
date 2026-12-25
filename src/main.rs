mod config;
mod hook;
mod membership;
mod mihomo;
mod model;
mod quality;
mod rpc;
mod reload;
mod runner;
mod sandbox;
mod speedtest;
mod stability;
mod updater;

use crate::config::{load_config, Paths};
use crate::mihomo::active_profile_from_uci;
use crate::runner::{run_once, RunOptions};
use crate::sandbox::discover_available_profiles;
use std::path::PathBuf;
use std::process::ExitCode;

fn print_usage() {
    eprintln!(
        "node-quality {}\n用法:\n  node-quality run [--profile <名称> | --all] [--no-reload] [--force-refresh] [--force-reload]\n    --no-reload 仅更新报告。--force-reload 仅在允许自动热重载时生效，仍需通过安全检查。\n  node-quality speedtest [--group <策略组> | --node <节点名>] [--secs <秒>] [--mb <MB>] [--threads <1-8>]\n  node-quality profiles\n  node-quality hook <yaml_path> [profile_name]\n  node-quality update [--check | --apply [--force]]\n  node-quality rpc list | call <method>\n  node-quality status\n  node-quality sync-cron\n  node-quality version",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() -> ExitCode {
    let _ = rustls_rustcrypto::provider().install_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return ExitCode::from(2);
    }

    let paths = Paths::resolve();
    match args[0].as_str() {
        "version" | "-V" | "--version" => {
            println!("node-quality {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "status" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&rpc::build_status_json(&paths))
                    .unwrap_or_else(|_| "{}".into())
            );
            ExitCode::SUCCESS
        }
        "profiles" => {
            let active = active_profile_from_uci().unwrap_or_default();
            let list = discover_available_profiles(&paths, &active);
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "active_profile": active,
                    "profiles": list
                }))
                .unwrap_or_else(|_| "{}".into())
            );
            ExitCode::SUCCESS
        }
        "sync-cron" => match load_config(&paths).and_then(|c| rpc::sync_crontab(&c)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("sync-cron failed: {e}");
                ExitCode::FAILURE
            }
        },
        "hook" => {
            if args.len() < 2 {
                eprintln!("hook requires <yaml_path>");
                return ExitCode::from(2);
            }
            let yaml_path = PathBuf::from(&args[1]);
            let explicit = args.get(2).map(String::as_str);
            match hook::run_hook(&yaml_path, explicit, &paths) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("node-quality hook failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "run" => {
            let mut opts = RunOptions::default();
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--no-reload" => opts.no_reload = true,
                    "--force-refresh" => opts.force_refresh = true,
                    "--force-reload" => opts.force_reload = true,
                    "--all" => opts.all_profiles = true,
                    "--profile" => {
                        if let Some(val) = args.get(i + 1) {
                            opts.profile = Some(val.clone());
                            i += 1;
                        } else {
                            eprintln!("--profile 需要提供订阅名称");
                            return ExitCode::from(2);
                        }
                    }
                    other => {
                        if let Some(val) = other.strip_prefix("--profile=") {
                            opts.profile = Some(val.to_string());
                        }
                    }
                }
                i += 1;
            }
            match run_once(&paths, &opts) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("node-quality run failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "speedtest" => {
            let mut group: Option<String> = None;
            let mut node: Option<String> = None;
            let mut secs: Option<u64> = None;
            let mut mb: Option<u64> = None;
            let mut threads: Option<usize> = None;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--group" => {
                        if let Some(val) = args.get(i + 1) {
                            group = Some(val.clone());
                            i += 1;
                        } else {
                            eprintln!("--group 需要提供策略组名称");
                            return ExitCode::from(2);
                        }
                    }
                    "--node" => {
                        if let Some(val) = args.get(i + 1) {
                            node = Some(val.clone());
                            i += 1;
                        } else {
                            eprintln!("--node 需要提供节点名称");
                            return ExitCode::from(2);
                        }
                    }
                    "--secs" => {
                        if let Some(val) = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) {
                            secs = Some(val);
                            i += 1;
                        } else {
                            eprintln!("--secs 需要提供正整数秒数");
                            return ExitCode::from(2);
                        }
                    }
                    "--mb" => {
                        if let Some(val) = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()) {
                            mb = Some(val);
                            i += 1;
                        } else {
                            eprintln!("--mb 需要提供正整数 MB 上限");
                            return ExitCode::from(2);
                        }
                    }
                    "--threads" => {
                        if let Some(val) = args.get(i + 1).and_then(|v| v.parse::<usize>().ok()) {
                            threads = Some(val);
                            i += 1;
                        } else {
                            eprintln!("--threads 需要提供 1-8 的并发连接数");
                            return ExitCode::from(2);
                        }
                    }
                    other => {
                        if let Some(val) = other.strip_prefix("--group=") {
                            group = Some(val.to_string());
                        } else if let Some(val) = other.strip_prefix("--node=") {
                            node = Some(val.to_string());
                        } else if let Some(val) = other.strip_prefix("--secs=").and_then(|v| v.parse::<u64>().ok()) {
                            secs = Some(val);
                        } else if let Some(val) = other.strip_prefix("--mb=").and_then(|v| v.parse::<u64>().ok()) {
                            mb = Some(val);
                        } else if let Some(val) = other.strip_prefix("--threads=").and_then(|v| v.parse::<usize>().ok()) {
                            threads = Some(val);
                        }
                    }
                }
                i += 1;
            }
            match speedtest::run_manual_speedtest(
                &paths,
                group.as_deref(),
                node.as_deref(),
                secs,
                mb,
                threads,
            ) {
                Ok(st) => {
                    let ok = st.result.as_ref().is_some_and(|r| r.ok);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&st).unwrap_or_else(|_| "{}".into())
                    );
                    if ok {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                Err(e) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": e })
                    );
                    ExitCode::FAILURE
                }
            }
        }
        "update" => {
            let mut apply = false;
            let mut force = false;
            for a in &args[1..] {
                match a.as_str() {
                    "--apply" => apply = true,
                    "--force" => force = true,
                    "--check" => apply = false,
                    _ => {}
                }
            }
            if apply {
                match updater::apply_github_update(&paths, force) {
                    Ok(msg) => {
                        println!("{msg}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("node-quality update failed: {e}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                let repo = load_config(&paths)
                    .map(|c| c.update_repo)
                    .unwrap_or_else(|_| updater::DEFAULT_UPDATE_REPO.to_string());
                let arch = updater::detect_opkg_arch();
                let res = updater::check_github_release(&repo, &arch);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&res).unwrap_or_else(|_| "{}".into())
                );
                if res.ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
        }
        "rpc" => {
            if args.get(1).map(String::as_str) == Some("list") {
                rpc::handle_rpc_list();
                ExitCode::SUCCESS
            } else if args.get(1).map(String::as_str) == Some("call") {
                let Some(method) = args.get(2).map(String::as_str) else {
                    println!("{{\"ok\":false,\"error\":\"missing method\"}}");
                    return ExitCode::SUCCESS;
                };
                rpc::handle_rpc_call(method, &paths);
                ExitCode::SUCCESS
            } else {
                println!("{{\"ok\":false,\"error\":\"invalid rpc subcommand\"}}");
                ExitCode::from(2)
            }
        }
        _ => {
            print_usage();
            ExitCode::from(2)
        }
    }
}
