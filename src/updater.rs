use crate::config::{
    atomic_write, format_timestamp_local, load_config, rotate_and_append_log, Paths,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UPDATE_REPO: &str = "haihaihailailo/openwrt-node-quality";
pub const DEFAULT_UPDATE_LOCK: &str = "/tmp/node-quality-update.lock";
pub const DEFAULT_UPDATE_STATE: &str = "/tmp/node-quality-update-state.json";
const MAX_IPK_BYTES: usize = 16 * 1024 * 1024; // 16 MiB
const MAX_SUMS_BYTES: usize = 64 * 1024; // 64 KiB
const UA: &str = concat!("openwrt-node-quality/", env!("CARGO_PKG_VERSION"));

const ALLOWED_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub ok: bool,
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub has_update: bool,
    pub is_downgrade: bool,
    pub arch: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub asset_url: String,
    pub checksums_url: String,
    pub release_url: String,
    pub published_at: String,
    pub notes: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub running: bool,
    pub stage: String,
    pub target_version: String,
    pub started_at: String,
    pub finished_at: String,
    pub message: String,
    pub error: String,
}

impl Default for UpdateProgress {
    fn default() -> Self {
        Self {
            running: false,
            stage: "idle".into(),
            target_version: String::new(),
            started_at: String::new(),
            finished_at: String::new(),
            message: String::new(),
            error: String::new(),
        }
    }
}

pub fn validate_repo_slug(slug: &str) -> Result<(), String> {
    let s = slug.trim();
    let Some((owner, repo)) = s.split_once('/') else {
        return Err("更新仓库格式必须为 owner/repo".into());
    };
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return Err("更新仓库格式必须为 owner/repo".into());
    }
    let valid_part = |p: &str| {
        p.len() <= 100
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            && !p.starts_with('.')
            && !p.ends_with('.')
    };
    if !valid_part(owner) || !valid_part(repo) {
        return Err("更新仓库名包含非法字符".into());
    }
    Ok(())
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let clean = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_allowed_https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.is_empty() || host_port.contains('@') {
        return false;
    }
    let host = host_port.split(':').next().unwrap_or("").to_ascii_lowercase();
    ALLOWED_HOSTS.contains(&host.as_str())
}

pub fn detect_opkg_arch() -> String {
    if let Ok(out) = Command::new("opkg").arg("print-architecture").output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut best: Option<(i32, String)> = None;
            for line in text.lines() {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 3 && cols[0] == "arch" {
                    let arch = cols[1];
                    if matches!(arch, "all" | "noarch") {
                        continue;
                    }
                    if let Ok(prio) = cols[2].parse::<i32>() {
                        if best.as_ref().is_none_or(|(bp, _)| prio > *bp) {
                            best = Some((prio, arch.to_string()));
                        }
                    }
                }
            }
            if let Some((_, arch)) = best {
                return arch;
            }
        }
    }
    "aarch64_cortex-a53".to_string()
}

pub fn parse_tag_from_release_location(location: &str) -> Option<String> {
    let trimmed = location.trim();
    let idx = trimmed.find("/releases/tag/")?;
    let rest = &trimmed[idx + "/releases/tag/".len()..];
    let tag = rest.split(['?', '#', '/']).next()?.trim();
    if tag.is_empty()
        || tag.len() > 64
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
    {
        return None;
    }
    Some(tag.to_string())
}

pub fn pick_asset_from_sha256sums(content: &str, arch: &str) -> Option<String> {
    let suffix_arch = format!("_{arch}.ipk");
    let mut fallback: Option<String> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let fname = parts.next()?.trim_start_matches('*');
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let base = Path::new(fname)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(fname);
        if base.starts_with("luci-app-node-quality_") && base.ends_with(&suffix_arch) {
            return Some(base.to_string());
        }
        if fallback.is_none() && base.starts_with("luci-app-node-quality_") && base.ends_with(".ipk") {
            fallback = Some(base.to_string());
        }
    }
    fallback
}

pub fn parse_sha256sums(content: &str, target_filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?.to_ascii_lowercase();
        let fname = parts.next()?.trim_start_matches('*');
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            let base = Path::new(fname)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(fname);
            if base == target_filename {
                return Some(hash);
            }
        }
    }
    None
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn build_direct_tls_agent(timeout_secs: u64) -> Agent {
    let crypto = Arc::new(rustls_rustcrypto::provider());
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(crypto)
        .build();

    Agent::config_builder()
        .tls_config(tls)
        .max_redirects(0) // 手动逐跳检查白名单域名，杜绝重定向到非官方域
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn fetch_with_whitelisted_redirects(
    agent: &Agent,
    initial_url: &str,
    max_bytes: usize,
) -> Result<(u16, Vec<u8>), String> {
    let mut cur_url = initial_url.to_string();
    for _hop in 0..=5 {
        if !is_allowed_https_url(&cur_url) {
            return Err(format!("安全拒绝：不允许的更新下载域名 ({cur_url})"));
        }
        let mut resp = agent
            .get(&cur_url)
            .header("User-Agent", UA)
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| format!("请求 GitHub 失败: {e}"))?;

        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "重定向响应缺少 Location 头".to_string())?;
            cur_url = loc.to_string();
            continue;
        }

        let body = resp
            .body_mut()
            .with_config()
            .limit(max_bytes as u64)
            .read_to_vec()
            .map_err(|e| format!("读取响应体失败或超出大小上限 ({max_bytes}B): {e}"))?;
        return Ok((status, body));
    }
    Err("更新下载重定向次数超过上限".into())
}

pub fn check_github_release(repo_slug: &str, arch: &str) -> UpdateCheckResult {
    let mut res = UpdateCheckResult {
        ok: false,
        current_version: CURRENT_VERSION.to_string(),
        latest_version: String::new(),
        tag_name: String::new(),
        has_update: false,
        is_downgrade: false,
        arch: arch.to_string(),
        asset_name: String::new(),
        asset_size: 0,
        asset_url: String::new(),
        checksums_url: String::new(),
        release_url: String::new(),
        published_at: String::new(),
        notes: String::new(),
        error: String::new(),
    };

    if let Err(e) = validate_repo_slug(repo_slug) {
        res.error = e;
        return res;
    }

    let api_url = format!("https://api.github.com/repos/{}/releases/latest", repo_slug.trim());
    let agent = build_direct_tls_agent(20);
    match fetch_with_whitelisted_redirects(&agent, &api_url, 512 * 1024) {
        Ok((200, raw)) => {
            if populate_from_api_json(&raw, arch, &mut res) {
                return res;
            }
        }
        Ok((404, _)) => {
            res.error = "仓库尚未发布任何 Release".into();
            return res;
        }
        Ok((status, _)) => {
            // 共享代理出口常见 GitHub API 403/429 匿名限流，自动降级到官网 302 跳转 + SHA256SUMS 通道
            if check_github_release_via_web(&agent, repo_slug.trim(), arch, &mut res) {
                return res;
            }
            if res.error.is_empty() {
                res.error = format!("GitHub API 返回 HTTP {status}");
            }
            return res;
        }
        Err(api_err) => {
            if check_github_release_via_web(&agent, repo_slug.trim(), arch, &mut res) {
                return res;
            }
            if res.error.is_empty() {
                res.error = api_err;
            }
            return res;
        }
    }

    res
}

fn check_github_release_via_web(
    agent: &Agent,
    repo_slug: &str,
    arch: &str,
    res: &mut UpdateCheckResult,
) -> bool {
    let latest_url = format!("https://github.com/{repo_slug}/releases/latest");
    if !is_allowed_https_url(&latest_url) {
        return false;
    }
    let Ok(resp) = agent
        .get(&latest_url)
        .header("User-Agent", UA)
        .call()
    else {
        return false;
    };

    let status = resp.status().as_u16();
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return false;
    }
    let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if !is_allowed_https_url(loc) {
        return false;
    }
    let Some(tag) = parse_tag_from_release_location(loc) else {
        return false;
    };
    let Some(cur_sv) = parse_semver(CURRENT_VERSION) else {
        res.error = "当前版本号格式异常".into();
        return false;
    };
    let Some(lat_sv) = parse_semver(&tag) else {
        res.error = format!("远端版本号格式异常 ({tag})");
        return false;
    };

    let checksums_url = format!("https://github.com/{repo_slug}/releases/download/{tag}/SHA256SUMS.txt");
    let sums_resp = fetch_with_whitelisted_redirects(agent, &checksums_url, MAX_SUMS_BYTES);
    let (asset_name, asset_url, final_sums_url) = match sums_resp {
        Ok((200, bytes)) => {
            let text = String::from_utf8_lossy(&bytes);
            if let Some(nm) = pick_asset_from_sha256sums(&text, arch) {
                let dl = format!("https://github.com/{repo_slug}/releases/download/{tag}/{nm}");
                (nm, dl, checksums_url)
            } else {
                (String::new(), String::new(), checksums_url)
            }
        }
        _ => {
            // 即使清单拉取短暂超时，仍允许返回版本检查结果（真正执行更新时会强制校验 SHA256SUMS.txt）
            let clean_ver = tag.trim_start_matches(['v', 'V']);
            let guess = format!("luci-app-node-quality_{clean_ver}-1_{arch}.ipk");
            let dl = format!("https://github.com/{repo_slug}/releases/download/{tag}/{guess}");
            (guess, dl, checksums_url)
        }
    };

    res.tag_name = tag.clone();
    res.latest_version = tag.trim_start_matches(['v', 'V']).to_string();
    res.has_update = lat_sv > cur_sv;
    res.is_downgrade = lat_sv < cur_sv;
    res.release_url = format!("https://github.com/{repo_slug}/releases/tag/{tag}");
    res.asset_name = asset_name;
    res.asset_url = asset_url;
    res.checksums_url = final_sums_url;
    res.error.clear();
    res.ok = true;
    true
}

fn populate_from_api_json(raw: &[u8], arch: &str, res: &mut UpdateCheckResult) -> bool {
    let Ok(v) = serde_json::from_slice::<JsonValue>(raw) else {
        res.error = "解析 GitHub Release JSON 失败".into();
        return false;
    };

    let tag = v
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    let latest_clean = tag.trim_start_matches(['v', 'V']).to_string();
    res.tag_name = tag.clone();
    res.latest_version = latest_clean.clone();
    res.release_url = v
        .get("html_url")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    res.published_at = v
        .get("published_at")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    res.notes = v
        .get("body")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .chars()
        .take(1500)
        .collect();

    let Some(cur_sv) = parse_semver(CURRENT_VERSION) else {
        res.error = "当前版本号格式异常".into();
        return false;
    };
    let Some(lat_sv) = parse_semver(&tag) else {
        res.error = format!("远端版本号格式异常 ({tag})");
        return false;
    };

    res.has_update = lat_sv > cur_sv;
    res.is_downgrade = lat_sv < cur_sv;

    if let Some(assets) = v.get("assets").and_then(JsonValue::as_array) {
        let suffix_arch = format!("_{arch}.ipk");
        let mut fallback_ipk: Option<(String, u64, String)> = None;
        for a in assets {
            let name = a.get("name").and_then(JsonValue::as_str).unwrap_or("");
            let dl = a
                .get("browser_download_url")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            let size = a.get("size").and_then(JsonValue::as_u64).unwrap_or(0);
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") || name.eq_ignore_ascii_case("SHA256SUMS") {
                res.checksums_url = dl.to_string();
            } else if name.starts_with("luci-app-node-quality_") && name.ends_with(&suffix_arch) {
                res.asset_name = name.to_string();
                res.asset_size = size;
                res.asset_url = dl.to_string();
            } else if fallback_ipk.is_none()
                && name.starts_with("luci-app-node-quality_")
                && name.ends_with(".ipk")
            {
                fallback_ipk = Some((name.to_string(), size, dl.to_string()));
            }
        }
        if res.asset_url.is_empty() {
            if let Some((nm, sz, dl)) = fallback_ipk {
                res.asset_name = nm;
                res.asset_size = sz;
                res.asset_url = dl;
            }
        }
    }

    res.ok = true;
    true
}

pub fn read_update_state() -> UpdateProgress {
    let state_path = PathBuf::from(DEFAULT_UPDATE_STATE);
    let mut st = fs::read_to_string(&state_path)
        .ok()
        .and_then(|s| serde_json::from_str::<UpdateProgress>(&s).ok())
        .unwrap_or_default();
    if st.running && !Path::new(DEFAULT_UPDATE_LOCK).exists() {
        st.running = false;
        st.stage = "idle".into();
    }
    st
}

fn write_update_state(st: &UpdateProgress) {
    if let Ok(bytes) = serde_json::to_vec(st) {
        let _ = atomic_write(Path::new(DEFAULT_UPDATE_STATE), &bytes);
    }
}

struct UpdateLock(PathBuf);
impl UpdateLock {
    fn acquire() -> Result<Self, String> {
        let dir = PathBuf::from(DEFAULT_UPDATE_LOCK);
        if fs::create_dir(&dir).is_ok() {
            let _ = fs::write(dir.join("pid"), std::process::id().to_string());
            return Ok(Self(dir));
        }
        if let Ok(raw) = fs::read_to_string(dir.join("pid")) {
            #[allow(unused_variables)]
            if let Ok(pid) = raw.trim().parse::<u32>() {
                #[cfg(unix)]
                if !Path::new(&format!("/proc/{pid}")).exists() {
                    let _ = fs::remove_dir_all(&dir);
                    if fs::create_dir(&dir).is_ok() {
                        let _ = fs::write(dir.join("pid"), std::process::id().to_string());
                        return Ok(Self(dir));
                    }
                }
            }
        }
        Err("已有在线更新任务正在运行".into())
    }
}
impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn apply_github_update(paths: &Paths, force_same: bool) -> Result<String, String> {
    let _lock = UpdateLock::acquire()?;
    let cfg = load_config(paths)?;
    let log = |m: &str| rotate_and_append_log(&paths.log_file, cfg.max_log_bytes, m);

    let mut st = UpdateProgress {
        running: true,
        stage: "checking".into(),
        target_version: String::new(),
        started_at: format_timestamp_local(),
        finished_at: String::new(),
        message: "正在向 GitHub 查询最新版本...".into(),
        error: String::new(),
    };
    write_update_state(&st);

    let result = apply_update_inner(&cfg.update_repo, force_same, &mut st, &log);
    st.running = false;
    st.finished_at = format_timestamp_local();
    match &result {
        Ok(msg) => {
            st.stage = "done".into();
            st.message = msg.clone();
            st.error.clear();
        }
        Err(err) => {
            st.stage = "error".into();
            st.error = err.clone();
            log(&format!("UPDATE_ERROR: {err}"));
        }
    }
    write_update_state(&st);
    result
}

fn apply_update_inner<F>(
    repo: &str,
    force_same: bool,
    st: &mut UpdateProgress,
    log: &F,
) -> Result<String, String>
where
    F: Fn(&str),
{
    let arch = detect_opkg_arch();
    let info = check_github_release(repo, &arch);
    if !info.ok {
        return Err(info.error);
    }
    if info.is_downgrade {
        return Err(format!(
            "安全拒绝降级：当前版本 {} 高于远端 {}",
            info.current_version, info.latest_version
        ));
    }
    if !info.has_update && !force_same {
        return Ok(format!("当前 v{} 已是最新版本，无需更新", info.current_version));
    }
    if info.asset_url.is_empty() || info.asset_name.is_empty() {
        return Err(format!("Release {} 中未找到匹配架构 {arch} 的 .ipk 资产", info.tag_name));
    }
    if info.checksums_url.is_empty() {
        return Err("安全拒绝：Release 缺少 SHA256SUMS.txt 校验清单".into());
    }
    if info.asset_size > MAX_IPK_BYTES as u64 {
        return Err(format!("安装包体积超限 ({} B)", info.asset_size));
    }

    st.target_version = info.latest_version.clone();
    st.stage = "downloading".into();
    st.message = format!("正在下载 {} 及校验清单...", info.asset_name);
    write_update_state(st);
    log(&format!(
        "UPDATE_START: repo={} target={} asset={} arch={}",
        repo, info.tag_name, info.asset_name, arch
    ));

    let agent = build_direct_tls_agent(45);

    // 1. 下载 SHA256SUMS.txt
    let (sc, sums_bytes) =
        fetch_with_whitelisted_redirects(&agent, &info.checksums_url, MAX_SUMS_BYTES)?;
    if sc != 200 {
        return Err(format!("下载 SHA256SUMS.txt 失败: HTTP {sc}"));
    }
    let sums_text = String::from_utf8_lossy(&sums_bytes);
    let expected_sha = parse_sha256sums(&sums_text, &info.asset_name).ok_or_else(|| {
        format!(
            "SHA256SUMS.txt 中未找到 {} 的校验值，已拒绝安装",
            info.asset_name
        )
    })?;

    // 2. 下载 .ipk 安装包
    let (ic, ipk_bytes) =
        fetch_with_whitelisted_redirects(&agent, &info.asset_url, MAX_IPK_BYTES)?;
    if ic != 200 {
        return Err(format!("下载安装包失败: HTTP {ic}"));
    }
    // 基础魔数检查：OpenWrt ipk 为 gzip 头 1f 8b
    if ipk_bytes.len() < 128 || ipk_bytes[0] != 0x1f || ipk_bytes[1] != 0x8b {
        return Err("下载文件不是有效的 OpenWrt gzip .ipk 安装包".into());
    }

    // 3. 逐字节 SHA-256 强制校验
    st.stage = "verifying".into();
    st.message = "正在核验安装包 SHA-256 完整性...".into();
    write_update_state(st);

    let actual_sha = sha256_hex(&ipk_bytes);
    if actual_sha != expected_sha {
        return Err(format!(
            "SHA-256 校验失败（期望 {}，实际 {}），已中止更新",
            &expected_sha[..12],
            &actual_sha[..12]
        ));
    }
    log(&format!(
        "UPDATE_VERIFIED: bytes={} sha256={}",
        ipk_bytes.len(),
        actual_sha
    ));

    // 4. 落盘至 /tmp 并执行 opkg install（自动保留 config.json / ip_cache.json / orders/）
    st.stage = "installing".into();
    st.message = format!("校验通过，正在安装 v{}...", info.latest_version);
    write_update_state(st);

    let tmp_ipk = PathBuf::from(format!("/tmp/nq-update-{}.ipk", std::process::id()));
    {
        let mut f = File::create(&tmp_ipk)
            .map_err(|e| format!("写入临时安装包失败 ({}): {e}", tmp_ipk.display()))?;
        f.write_all(&ipk_bytes)
            .map_err(|e| format!("写出临时安装包失败: {e}"))?;
        let _ = f.sync_all();
    }

    let opkg_out = Command::new("opkg")
        .args(["install", "--force-reinstall", tmp_ipk.to_str().unwrap_or("")])
        .output();
    let _ = fs::remove_file(&tmp_ipk);

    let out = opkg_out.map_err(|e| format!("执行 opkg 失败: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        return Err(format!(
            "opkg 安装失败 ({}): {} {}",
            out.status,
            stderr.trim(),
            stdout.trim()
        ));
    }

    let msg = format!(
        "已成功更新至 v{}（SHA-256 校验通过，原配置已保留，请刷新页面）",
        info.latest_version
    );
    log(&format!("UPDATE_DONE: {msg}"));
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_blocks_downgrade() {
        assert_eq!(parse_semver("v1.1.0"), Some((1, 1, 0)));
        assert_eq!(parse_semver("1.0.0-1"), Some((1, 0, 0)));
        assert!(parse_semver("v1.1.0") > parse_semver("1.0.0"));
        assert!(parse_semver("v0.9.9") < parse_semver("1.0.0"));
        assert_eq!(parse_semver("bad.ver"), None);
    }

    #[test]
    fn url_whitelist_enforces_official_github_https_only() {
        assert!(is_allowed_https_url("https://api.github.com/repos/a/b/releases/latest"));
        assert!(is_allowed_https_url("https://github.com/a/b/releases/download/v1.1.0/x.ipk"));
        assert!(is_allowed_https_url("https://objects.githubusercontent.com/github-production-release-asset/123"));
        assert!(is_allowed_https_url("https://release-assets.githubusercontent.com/abc"));
        // 拒绝明文 HTTP、任意域名、伪造子域、userinfo 欺骗
        assert!(!is_allowed_https_url("http://github.com/a/b"));
        assert!(!is_allowed_https_url("https://evil.example.com/x.ipk"));
        assert!(!is_allowed_https_url("https://github.com.evil.com/x.ipk"));
        assert!(!is_allowed_https_url("https://github.com@evil.com/x.ipk"));
    }

    #[test]
    fn parses_sha256sums_and_verifies_digest() {
        let payload = b"sample ipk payload bytes";
        let digest = sha256_hex(payload);
        let sums = format!(
            "# comment\n{digest}  luci-app-node-quality_1.1.0-1_aarch64_cortex-a53.ipk\n"
        );
        let found = parse_sha256sums(&sums, "luci-app-node-quality_1.1.0-1_aarch64_cortex-a53.ipk");
        assert_eq!(found.as_deref(), Some(digest.as_str()));
        assert!(parse_sha256sums(&sums, "other.ipk").is_none());
    }

    #[test]
    fn repo_slug_validation_rejects_injection() {
        assert!(validate_repo_slug("haihaihailailo/openwrt-node-quality").is_ok());
        assert!(validate_repo_slug("bad/repo/extra").is_err());
        assert!(validate_repo_slug("owner/repo?foo=1").is_err());
        assert!(validate_repo_slug("../evil").is_err());
    }

    #[test]
    fn web_redirect_fallback_parses_tag_and_picks_arch_asset() {
        assert_eq!(
            parse_tag_from_release_location(
                "https://github.com/haihaihailailo/openwrt-node-quality/releases/tag/v1.2.1"
            )
            .as_deref(),
            Some("v1.2.1")
        );
        assert_eq!(
            parse_tag_from_release_location("https://github.com/a/b/releases/tag/v1.2.1?foo=1")
                .as_deref(),
            Some("v1.2.1")
        );
        assert!(parse_tag_from_release_location("https://github.com/a/b/releases").is_none());

        let h = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let sums = format!(
            "{h}  luci-app-node-quality_1.2.1-1_x86_64.ipk\n{h}  luci-app-node-quality_1.2.1-1_aarch64_cortex-a53.ipk\n"
        );
        assert_eq!(
            pick_asset_from_sha256sums(&sums, "aarch64_cortex-a53").as_deref(),
            Some("luci-app-node-quality_1.2.1-1_aarch64_cortex-a53.ipk")
        );
    }
}
