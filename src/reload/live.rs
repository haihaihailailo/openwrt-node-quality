use super::{read_regular, Control, Snapshot};
use crate::config::{load_config, AppConfig, Paths};
use crate::mihomo::{clash_pid, uci_get, MihomoClient};
use crate::sandbox::validate_profile_name;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq)]
struct Identity {
    proc_dir: PathBuf,
    started: u64,
    core: PathBuf,
    runtime: PathBuf,
    safe_paths: Option<OsString>,
}

fn flag(args: &[&str], key: &str) -> Option<PathBuf> {
    let mut values = args.windows(2).filter(|w| w[0] == key).map(|w| w[1]);
    let value = values.next()?;
    (values.next().is_none() && !value.is_empty()).then(|| PathBuf::from(value))
}

fn identity(client: &MihomoClient, paths: &Paths) -> Result<Identity, String> {
    if !client.matches_controller() {
        return Err("本机控制器设置已变化".into());
    }
    validate_profile_name(&client.profile_name)?;
    let cfg_path = uci_get("openclash.config.config_path").ok_or("当前订阅未就绪")?;
    let source = Path::new(&cfg_path);
    let file = source.file_name().ok_or("订阅路径无效")?;
    let home = paths.openclash_config_dir().parent().ok_or("OpenClash 目录无效")?;
    let runtime = home.join(file);
    if source.parent() != Some(paths.openclash_config_dir())
        || !matches!(source.extension().and_then(|v| v.to_str()), Some("yaml" | "yml"))
        || source.file_stem().and_then(|s| s.to_str()) != Some(client.profile_name.as_str())
        || !runtime.is_absolute()
    {
        return Err("激活订阅发生变化或运行路径不匹配".into());
    }
    let pid = clash_pid().and_then(|s| s.parse::<u32>().ok()).ok_or("未找到唯一活动内核")?;
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    // Field 22 is the start time. The process name in parentheses can contain spaces.
    let stat = fs::read_to_string(proc_dir.join("stat")).map_err(|_| "内核运行状态不可读")?;
    let started = stat.rsplit_once(')').and_then(|(_, s)| s.split_whitespace().nth(19))
        .and_then(|s| s.parse().ok()).ok_or("内核启动时间不可读")?;
    let cmd = fs::read_to_string(proc_dir.join("cmdline")).map_err(|_| "无法核实内核启动参数")?;
    let args: Vec<_> = cmd.split('\0').collect();
    let core = fs::read_link(proc_dir.join("exe")).map_err(|_| "无法核实内核路径")?;
    if flag(&args, "-f").as_deref() != Some(runtime.as_path())
        || flag(&args, "-d").as_deref() != Some(home)
        || !["clash_meta", "clash"].iter().any(|bin| {
            fs::canonicalize(home.join("core").join(bin)).as_ref().ok() == Some(&core)
        })
    {
        return Err("活动内核或运行文件与订阅不匹配".into());
    }
    let env = fs::read(proc_dir.join("environ")).map_err(|_| "无法读取内核校验环境")?;
    let safe_paths = env.split(|&b| b == 0).find_map(|s| s.strip_prefix(b"SAFE_PATHS="))
        .map(|v| std::str::from_utf8(v).map(OsString::from)).transpose()
        .map_err(|_| "内核安全路径编码异常")?;
    Ok(Identity { proc_dir, started, core, runtime, safe_paths })
}

fn report_digest(paths: &Paths, profile: &str) -> Result<Option<[u8; 32]>, String> {
    let file = paths.order_file(profile);
    match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Ok(Some(Sha256::digest(read_regular(&file)?).into())),
    }
}

// A user can have temporarily switched the routing mode, TUN or a listener
// from a dashboard. Applying the file must not undo that change.
pub(super) fn network_matches(raw: &str, live: &serde_json::Value) -> Result<(), String> {
    let cfg: serde_yaml::Value = serde_yaml::from_str(raw).map_err(|_| "无法核实运行配置")?;
    let mode = cfg["mode"].as_str().unwrap_or("rule");
    if !live["mode"].as_str().is_some_and(|m| mode.eq_ignore_ascii_case(m))
        || cfg["tun"]["enable"].as_bool().unwrap_or(false)
            != live["tun"]["enable"].as_bool().unwrap_or(false)
    {
        return Err("当前路由模式或 TUN 与文件不一致，停止热重载".into());
    }
    for key in ["port", "socks-port", "mixed-port", "redir-port", "tproxy-port"] {
        if let Some(value) = cfg.get(key) {
            let port = value.as_u64().or_else(|| value.as_str()?.parse().ok());
            if port.is_none() || port != live[key].as_u64() {
                return Err("现网监听端口与文件不一致，停止热重载".into());
            }
        }
    }
    if let Some(lan) = cfg["allow-lan"].as_bool() {
        if live["allow-lan"].as_bool() != Some(lan) {
            return Err("局域网访问设置与文件不一致，停止热重载".into());
        }
    }
    Ok(())
}

pub(crate) struct Active<'a> {
    client: &'a MihomoClient,
    paths: &'a Paths,
    settings: &'a AppConfig,
    original: Identity,
    digest: [u8; 32],
    previous_report: Option<[u8; 32]>,
    pub(super) start: Snapshot,
}

impl<'a> Active<'a> {
    pub(crate) fn capture(
        client: &'a MihomoClient,
        paths: &'a Paths,
        settings: &'a AppConfig,
        proxies: &serde_json::Value,
    ) -> Result<Self, String> {
        let original = identity(client, paths)?;
        let digest = Sha256::digest(read_regular(&original.runtime)?).into();
        Ok(Self {
            client, paths, settings, original, digest,
            previous_report: report_digest(paths, &client.profile_name)?,
            start: Snapshot::read(proxies)?,
        })
    }

    pub(super) fn profile(&self) -> &str {
        &self.client.profile_name
    }

    pub(super) fn runtime(&self) -> &Path {
        &self.original.runtime
    }

    pub(super) fn read_original(&self) -> Result<String, String> {
        let raw = read_regular(self.runtime())?;
        if <[u8; 32]>::from(Sha256::digest(raw.as_bytes())) != self.digest {
            return Err("巡检期间运行配置已改变，取消热重载".into());
        }
        Ok(raw)
    }
}

impl Control for Active<'_> {
    fn bound(&self) -> Result<(), String> {
        if identity(self.client, self.paths)? != self.original {
            return Err("活动内核或订阅变化，已停止操作".into());
        }
        Ok(())
    }

    fn current(&self) -> Result<(), String> {
        self.bound()?;
        if report_digest(self.paths, self.profile())? != self.previous_report {
            return Err("巡检期间排序报告已被修改，取消热重载".into());
        }
        if load_config(self.paths).as_ref() != Ok(self.settings)
            || self.paths.speedtest_lock_dir().exists()
            || uci_get("openclash.config.enable").as_deref() == Some("0")
        {
            return Err("巡检设置改变、正在测速或 OpenClash 已停用，取消热重载".into());
        }
        Ok(())
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        Snapshot::read(&self.client.fetch_proxies().map_err(|_| "无法回读控制器代理组")?)
    }

    fn check_network(&self, raw: &str) -> Result<(), String> {
        network_matches(raw, &self.client.fetch_config().map_err(|_| "无法核实当前路由与监听设置")?)
    }

    fn validate(&self, candidate: &Path) -> Result<(), String> {
        let mut cmd = Command::new(&self.original.core);
        cmd.arg("-t").arg("-d").arg(self.runtime().parent().ok_or("运行目录无效")?)
            .arg("-f").arg(candidate)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .env_remove("SAFE_PATHS");
        if let Some(paths) = &self.original.safe_paths {
            cmd.env("SAFE_PATHS", paths);
        }
        let mut child = cmd.spawn().map_err(|_| "无法启动内核配置校验")?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) => return Err("内核未通过配置校验，保留原配置".into()),
                Ok(None) if started.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(60));
                }
                _ => {
                    // Only the short-lived -t validation process is ours.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("内核配置校验超时或异常，保留原配置".into());
                }
            }
        }
    }

    fn load(&self, file: &Path) -> Result<u16, String> {
        self.client.reload_path(file)
    }

    fn select(&self, group: &str, name: &str) -> bool {
        self.client.switch_group(group, name)
    }
}
