use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_BASE_DIR: &str = "/etc/openclash/node-quality";
pub const DEFAULT_OC_CONFIG_DIR: &str = "/etc/openclash/config";
pub const DEFAULT_LOG_FILE: &str = "/tmp/node-quality.log";
pub const DEFAULT_LOCK_DIR: &str = "/tmp/node-quality.lock";
pub const DEFAULT_STATE_FILE: &str = "/tmp/node-quality-state.json";
pub const DEFAULT_SPEEDTEST_LOCK_DIR: &str = "/tmp/node-quality-speedtest.lock";
pub const DEFAULT_SPEEDTEST_STATE_FILE: &str = "/tmp/node-quality-speedtest.json";
pub const PROBE_SLOTS: usize = 4;
pub const PROBE_BASE_PORT: u16 = 17896; // 17896, 17897, 17898, 17899

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegionStrategy {
    /// 普通地区自动组按「纯净度 + 延迟 + 决赛圈实测速度」三维综合评分采用 Fallback 严格固定顺位（v1.4.0+ 默认）
    WeightedFallback,
    /// 普通地区自动组保持原生低延迟 url-test，仅 AI 自动组按纯净度锁定
    LatencyFirst,
    /// 普通地区自动组按纯净度分层，但对相对同区最快明显高延迟的节点自动降档兜底
    Balanced,
    /// 普通地区自动组与 AI 自动组均严格按 8 档纯净度分层（v1.2.x 旧行为）
    PurityFirst,
}

impl Default for RegionStrategy {
    fn default() -> Self {
        Self::WeightedFallback
    }
}

impl RegionStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WeightedFallback => "weighted_fallback",
            Self::LatencyFirst => "latency_first",
            Self::Balanced => "balanced",
            Self::PurityFirst => "purity_first",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "weighted_fallback" => Some(Self::WeightedFallback),
            "latency_first" => Some(Self::LatencyFirst),
            "balanced" => Some(Self::Balanced),
            "purity_first" => Some(Self::PurityFirst),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiStrategy {
    /// 纯净度优先 + 低速安全让位：坚守 8 档纯净度，仅低速干净节点自动让位给同区高速干净节点（T1-T3），绝不降进脏 IP（默认）
    PurityBalanced,
    /// 严格纯净度优先：死守最高纯净度档，绝不跨档，仅同档内按速度破平
    PurityStrict,
    /// 三维综合评分优先：按纯净度 + 延迟 + 速度综合分排序（带冠军防震荡粘性）
    Weighted,
}

impl Default for AiStrategy {
    fn default() -> Self {
        Self::PurityBalanced
    }
}

impl AiStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PurityBalanced => "purity_balanced",
            Self::PurityStrict => "purity_strict",
            Self::Weighted => "weighted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "purity_balanced" => Some(Self::PurityBalanced),
            "purity_strict" => Some(Self::PurityStrict),
            "weighted" => Some(Self::Weighted),
            _ => None,
        }
    }
}

/// Only known, unauthenticated, bodyless HTTPS endpoints can be probed.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResponseTarget {
    #[default]
    Google,
    Cloudflare,
    Off,
}

impl ResponseTarget {
    pub fn url(self) -> Option<&'static str> {
        match self {
            Self::Google => Some("https://www.google.com/generate_204"),
            Self::Cloudflare => Some("https://cp.cloudflare.com/generate_204"),
            Self::Off => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub enabled: bool,
    pub cron_enabled: bool,
    pub cron_hour: u8,
    pub cron_minute: u8,
    pub cache_ttl_hours: u32,
    pub cache_prune_days: u32,
    pub max_cache_entries: usize,
    pub delay_penalty_ms: u32,
    pub region_strategy: RegionStrategy,
    pub response_target: ResponseTarget,
    pub ai_strategy: AiStrategy,
    pub region_delay_gap_ms: u32,
    pub region_delay_ratio_pct: u32,
    pub speedtest_enabled: bool,
    pub speedtest_url: String,
    pub speedtest_top_k: usize,
    pub speedtest_threads: usize,
    pub speedtest_max_secs: u64,
    pub speedtest_max_mb: u64,
    pub speedtest_manual_threads: usize,
    pub speedtest_manual_secs: u64,
    pub speedtest_manual_mb: u64,
    pub speed_cache_ttl_hours: u32,
    pub weight_purity: u8,
    pub weight_delay: u8,
    pub weight_speed: u8,
    pub sticky_score_margin: u8,
    pub speed_min_mbps: u32,
    pub concurrency: usize,
    pub min_valid_percent: u8,
    pub auto_reload: bool,
    pub cron_all_profiles: bool,
    pub max_log_bytes: u64,
    pub update_repo: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cron_enabled: true,
            cron_hour: 4,
            cron_minute: 30,
            cache_ttl_hours: 72,
            cache_prune_days: 7,
            max_cache_entries: 2000,
            delay_penalty_ms: 1500,
            region_strategy: RegionStrategy::WeightedFallback,
            response_target: ResponseTarget::default(),
            ai_strategy: AiStrategy::PurityBalanced,
            region_delay_gap_ms: 50,
            region_delay_ratio_pct: 180,
            speedtest_enabled: true,
            speedtest_url: crate::speedtest::DEFAULT_SPEEDTEST_URL.to_string(),
            speedtest_top_k: 3,
            speedtest_threads: 2,
            speedtest_max_secs: 3,
            speedtest_max_mb: 25,
            speedtest_manual_threads: 4,
            speedtest_manual_secs: 5,
            speedtest_manual_mb: 200,
            speed_cache_ttl_hours: 24,
            weight_purity: 25,
            weight_delay: 35,
            weight_speed: 40,
            sticky_score_margin: 5,
            speed_min_mbps: 15,
            concurrency: 4,
            min_valid_percent: 50,
            auto_reload: true,
            cron_all_profiles: false,
            max_log_bytes: 1024 * 1024, // 1 MiB
            update_repo: crate::updater::DEFAULT_UPDATE_REPO.to_string(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.cron_hour > 23 {
            return Err("cron_hour 必须在 0-23 之间".into());
        }
        if self.cron_minute > 59 {
            return Err("cron_minute 必须在 0-59 之间".into());
        }
        if !(1..=720).contains(&self.cache_ttl_hours) {
            return Err("cache_ttl_hours 必须在 1-720 之间".into());
        }
        if !(1..=30).contains(&self.cache_prune_days) {
            return Err("cache_prune_days 必须在 1-30 之间".into());
        }
        if !(100..=5000).contains(&self.max_cache_entries) {
            return Err("max_cache_entries 必须在 100-5000 之间".into());
        }
        if !(200..=10000).contains(&self.delay_penalty_ms) {
            return Err("delay_penalty_ms 必须在 200-10000 之间".into());
        }
        if !(20..=1000).contains(&self.region_delay_gap_ms) {
            return Err("region_delay_gap_ms 必须在 20-1000 之间".into());
        }
        if !(110..=500).contains(&self.region_delay_ratio_pct) {
            return Err("region_delay_ratio_pct 必须在 110-500 之间".into());
        }
        crate::speedtest::validate_speedtest_url(&self.speedtest_url)?;
        if !(1..=6).contains(&self.speedtest_top_k) {
            return Err("speedtest_top_k 必须在 1-6 之间".into());
        }
        if !(1..=8).contains(&self.speedtest_threads) {
            return Err("speedtest_threads 必须在 1-8 之间".into());
        }
        if !(2..=15).contains(&self.speedtest_max_secs) {
            return Err("speedtest_max_secs 必须在 2-15 之间".into());
        }
        if !(2..=200).contains(&self.speedtest_max_mb) {
            return Err("speedtest_max_mb 必须在 2-200 之间".into());
        }
        if !(1..=8).contains(&self.speedtest_manual_threads) {
            return Err("speedtest_manual_threads 必须在 1-8 之间".into());
        }
        if !(2..=15).contains(&self.speedtest_manual_secs) {
            return Err("speedtest_manual_secs 必须在 2-15 之间".into());
        }
        if !(5..=1000).contains(&self.speedtest_manual_mb) {
            return Err("speedtest_manual_mb 必须在 5-1000 之间".into());
        }
        if !(1..=168).contains(&self.speed_cache_ttl_hours) {
            return Err("speed_cache_ttl_hours 必须在 1-168 之间".into());
        }
        if self.weight_purity > 100 || self.weight_delay > 100 || self.weight_speed > 100 {
            return Err("纯净度/延迟/速度权重必须在 0-100 之间".into());
        }
        let weight_sum =
            u16::from(self.weight_purity) + u16::from(self.weight_delay) + u16::from(self.weight_speed);
        if weight_sum == 0 {
            return Err("纯净度/延迟/速度三项权重之和必须大于 0".into());
        }
        if self.sticky_score_margin > 30 {
            return Err("sticky_score_margin 必须在 0-30 之间".into());
        }
        if !(1..=200).contains(&self.speed_min_mbps) {
            return Err("speed_min_mbps 必须在 1-200 之间".into());
        }
        if !(1..=8).contains(&self.concurrency) {
            return Err("concurrency 必须在 1-8 之间".into());
        }
        if !(10..=100).contains(&self.min_valid_percent) {
            return Err("min_valid_percent 必须在 10-100 之间".into());
        }
        if !(65536..=10 * 1024 * 1024).contains(&self.max_log_bytes) {
            return Err("max_log_bytes 必须在 64KiB-10MiB 之间".into());
        }
        crate::updater::validate_repo_slug(&self.update_repo)?;
        Ok(())
    }

    pub fn cache_ttl_secs(&self) -> u64 {
        u64::from(self.cache_ttl_hours) * 3600
    }

    pub fn speed_cache_ttl_secs(&self) -> u64 {
        u64::from(self.speed_cache_ttl_hours) * 3600
    }

    pub fn cache_prune_secs(&self) -> u64 {
        u64::from(self.cache_prune_days) * 86400
    }
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub base_dir: PathBuf,
    pub log_file: PathBuf,
    pub lock_dir: PathBuf,
    pub state_file: PathBuf,
    pub oc_config_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Self {
        let base_dir = std::env::var_os("NODE_QUALITY_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_BASE_DIR));
        let log_file = std::env::var_os("NODE_QUALITY_LOG")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_LOG_FILE));
        let lock_dir = std::env::var_os("NODE_QUALITY_LOCK")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_LOCK_DIR));
        let state_file = std::env::var_os("NODE_QUALITY_STATE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_STATE_FILE));
        let oc_config_dir = std::env::var_os("NODE_QUALITY_OC_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_OC_CONFIG_DIR));
        Self {
            base_dir,
            log_file,
            lock_dir,
            state_file,
            oc_config_dir,
        }
    }

    pub fn openclash_config_dir(&self) -> &Path {
        &self.oc_config_dir
    }

    pub fn config_file(&self) -> PathBuf {
        self.base_dir.join("config.json")
    }

    pub fn cache_file(&self) -> PathBuf {
        self.base_dir.join("ip_cache.json")
    }

    pub fn speed_cache_file(&self) -> PathBuf {
        self.base_dir.join("speed_cache.json")
    }

    pub fn speedtest_state_file(&self) -> PathBuf {
        std::env::var_os("NODE_QUALITY_SPEEDTEST_STATE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SPEEDTEST_STATE_FILE))
    }

    pub fn speedtest_lock_dir(&self) -> PathBuf {
        std::env::var_os("NODE_QUALITY_SPEEDTEST_LOCK")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SPEEDTEST_LOCK_DIR))
    }

    pub fn orders_dir(&self) -> PathBuf {
        self.base_dir.join("orders")
    }

    pub fn order_file(&self, profile: &str) -> PathBuf {
        self.orders_dir().join(format!("{profile}.json"))
    }
}

pub fn load_config(paths: &Paths) -> Result<AppConfig, String> {
    let p = paths.config_file();
    if !p.exists() {
        return Ok(AppConfig::default());
    }
    let raw = fs::read_to_string(&p)
        .map_err(|e| format!("读取配置文件失败 ({}): {e}", p.display()))?;
    let cfg: AppConfig = serde_json::from_str(&raw)
        .map_err(|e| format!("配置文件 JSON 损坏，已拒绝静默覆盖 ({}): {e}", p.display()))?;
    cfg.validate()?;
    Ok(cfg)
}

pub fn save_config(paths: &Paths, cfg: &AppConfig) -> Result<(), String> {
    cfg.validate()?;
    let data = serde_json::to_vec_pretty(cfg)
        .map_err(|e| format!("序列化配置失败: {e}"))?;
    atomic_write(&paths.config_file(), &data)
}

pub fn atomic_write(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录失败 ({}): {e}", parent.display()))?;
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        std::process::id(),
        nanos
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("创建临时文件失败 ({}): {e}", tmp_path.display()))?;
        f.write_all(content)
            .map_err(|e| format!("写入临时文件失败: {e}"))?;
        f.sync_all()
            .map_err(|e| format!("刷盘失败: {e}"))?;
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("原子替换文件失败 ({}): {e}", path.display())
    })
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn format_timestamp_local() -> String {
    // OpenWrt musl 下调用系统 date 获取本地时区格式化时间，回退 UTC Unix 秒
    #[cfg(unix)]
    {
        if let Ok(out) = std::process::Command::new("date")
            .arg("+%Y-%m-%d %H:%M:%S")
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    format!("ts:{}", now_unix())
}

pub fn rotate_and_append_log(log_path: &Path, max_bytes: u64, line: &str) {
    if let Ok(meta) = fs::metadata(log_path) {
        if meta.len() >= max_bytes {
            let keep = (max_bytes / 4).clamp(16 * 1024, 256 * 1024) as usize;
            if let Ok(bytes) = fs::read(log_path) {
                let start = bytes.len().saturating_sub(keep);
                let slice = &bytes[start..];
                let aligned = slice
                    .iter()
                    .position(|&b| b == b'\n')
                    .map(|idx| &slice[idx + 1..])
                    .unwrap_or(slice);
                let _ = atomic_write(log_path, aligned);
            }
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(f, "{} {}", format_timestamp_local(), line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let cfg = AppConfig::default();
        assert!(cfg.validate().is_ok());
        let packaged: AppConfig =
            serde_json::from_str(include_str!("../openwrt/etc/openclash/node-quality/config.json"))
                .expect("packaged config.json must deserialize cleanly");
        assert_eq!(packaged, cfg, "packaged config.json must stay in sync with AppConfig::default()");
        assert_eq!(cfg.cron_hour, 4);
        assert_eq!(cfg.cron_minute, 30);
        assert_eq!(cfg.cache_ttl_hours, 72);
        assert_eq!(cfg.region_strategy, RegionStrategy::WeightedFallback);
        assert_eq!(cfg.ai_strategy, AiStrategy::PurityBalanced);
        assert_eq!(cfg.region_delay_gap_ms, 50);
        assert_eq!(cfg.region_delay_ratio_pct, 180);
        assert!(cfg.speedtest_enabled);
        assert_eq!(cfg.speedtest_top_k, 3);
        assert_eq!(cfg.speedtest_threads, 2);
        assert_eq!(cfg.speedtest_max_secs, 3);
        assert_eq!(cfg.speedtest_max_mb, 25);
        assert_eq!(cfg.speedtest_manual_threads, 4);
        assert_eq!(cfg.speedtest_manual_mb, 200);
        assert_eq!(cfg.weight_purity, 25);
        assert_eq!(cfg.weight_delay, 35);
        assert_eq!(cfg.weight_speed, 40);
    }

    #[test]
    fn legacy_config_without_region_strategy_deserializes_with_defaults() {
        let legacy = r#"{"enabled":true,"cron_hour":5,"delay_penalty_ms":1200}"#;
        let cfg: AppConfig = serde_json::from_str(legacy).unwrap();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.cron_hour, 5);
        assert_eq!(cfg.delay_penalty_ms, 1200);
        assert_eq!(cfg.region_strategy, RegionStrategy::WeightedFallback);
        assert_eq!(cfg.response_target, ResponseTarget::Google);
        assert_eq!(cfg.ai_strategy, AiStrategy::PurityBalanced);
        assert_eq!(cfg.region_delay_gap_ms, 50);
        assert_eq!(cfg.region_delay_ratio_pct, 180);
        assert!(cfg.speedtest_enabled);
        assert_eq!(cfg.speedtest_top_k, 3);
    }

    #[test]
    fn existing_v13_config_preserves_explicit_latency_first() {
        let v13 = r#"{"enabled":true,"region_strategy":"latency_first"}"#;
        let cfg: AppConfig = serde_json::from_str(v13).unwrap();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.region_strategy, RegionStrategy::LatencyFirst);
        assert_eq!(cfg.ai_strategy, AiStrategy::PurityBalanced);
        assert!(cfg.speedtest_enabled);
    }

    #[test]
    fn invalid_config_is_rejected() {
        let mut cfg = AppConfig::default();
        cfg.cron_hour = 24;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.concurrency = 0;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.delay_penalty_ms = 50;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.region_delay_gap_ms = 5;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.region_delay_ratio_pct = 100;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.speedtest_url = "http://127.0.0.1/test".into();
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.weight_purity = 0;
        cfg.weight_delay = 0;
        cfg.weight_speed = 0;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.speedtest_top_k = 0;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.speedtest_threads = 0;
        assert!(cfg.validate().is_err());

        cfg = AppConfig::default();
        cfg.speedtest_manual_threads = 9;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn corrupt_config_returns_err_instead_of_resetting() {
        let tmp = std::env::temp_dir().join(format!("nq_cfg_test_{}", now_unix()));
        let paths = Paths {
            base_dir: tmp.clone(),
            log_file: tmp.join("t.log"),
            lock_dir: tmp.join("t.lock"),
            state_file: tmp.join("state.json"),
            oc_config_dir: tmp.join("oc_cfg"),
        };
        fs::create_dir_all(&tmp).unwrap();
        fs::write(paths.config_file(), b"{bad json").unwrap();
        assert!(load_config(&paths).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }
}
