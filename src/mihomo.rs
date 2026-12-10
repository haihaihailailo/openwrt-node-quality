use crate::config::{PROBE_BASE_PORT, PROBE_SLOTS};
use crate::hook::{probe_group_name, probe_slot_port, PROBE_GROUP_PREFIX};
use crate::model::{is_info_node, DiscoveredNode, TARGET_REGIONS};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::fs;
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use ureq::Agent;

#[derive(Debug, Clone)]
pub struct ProbeSlot {
    pub group_name: String,
    pub port: u16,
}

#[derive(Debug, Clone)]
pub struct MihomoClient {
    pub base_url: String,
    pub auth_header: String,
    pub profile_name: String,
    pub proxy_auth: Option<String>, // "user:pass"，仅存内存，绝不写入日志
    agent: Agent,
}

fn uci_get(key: &str) -> Option<String> {
    let out = Command::new("uci").args(["-q", "get", key]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

pub fn clash_pid() -> Option<String> {
    let out = Command::new("pidof").arg("clash").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn active_profile_from_uci() -> Option<String> {
    let cfg_path = uci_get("openclash.config.config_path")?;
    let fname = Path::new(&cfg_path).file_name()?.to_str()?;
    Some(
        fname
            .strip_suffix(".yaml")
            .or_else(|| fname.strip_suffix(".yml"))
            .unwrap_or(fname)
            .to_string(),
    )
}

fn read_proxy_auth_from_running_yaml(cfg_path: &str) -> Option<String> {
    let fname = Path::new(cfg_path).file_name()?.to_str()?;
    let run_cfg = Path::new("/etc/openclash").join(fname);
    let raw = fs::read_to_string(run_cfg).ok()?;
    let val: serde_yaml::Value = serde_yaml::from_str(&raw).ok()?;
    let auths = val
        .as_mapping()?
        .get(serde_yaml::Value::String("authentication".into()))?
        .as_sequence()?;
    auths.first()?.as_str().map(ToString::to_string)
}

impl MihomoClient {
    pub fn from_endpoint(
        base_url: String,
        secret: String,
        profile_name: String,
        proxy_auth: Option<String>,
    ) -> Self {
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .build()
            .new_agent();

        Self {
            base_url,
            auth_header: format!("Bearer {secret}"),
            profile_name,
            proxy_auth,
            agent,
        }
    }

    pub fn from_openclash_uci() -> Result<Self, String> {
        if clash_pid().is_none() {
            return Err("OpenClash 内核未运行".into());
        }
        let cfg_path = uci_get("openclash.config.config_path")
            .ok_or_else(|| "openclash.config.config_path 为空".to_string())?;
        let fname = Path::new(&cfg_path)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "无法解析当前订阅名称".to_string())?;
        let profile_name = fname
            .strip_suffix(".yaml")
            .or_else(|| fname.strip_suffix(".yml"))
            .unwrap_or(fname)
            .to_string();

        let port = uci_get("openclash.config.cn_port").unwrap_or_else(|| "9090".into());
        let secret = uci_get("openclash.config.dashboard_password").unwrap_or_default();
        let proxy_auth = read_proxy_auth_from_running_yaml(&cfg_path);

        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .build()
            .new_agent();

        let client = Self {
            base_url: format!("http://127.0.0.1:{port}"),
            auth_header: format!("Bearer {secret}"),
            profile_name,
            proxy_auth,
            agent,
        };
        client.check_controller()?;
        Ok(client)
    }

    pub fn check_controller(&self) -> Result<(), String> {
        let url = format!("{}/version", self.base_url);
        let resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
            .map_err(|e| format!("无法连接 OpenClash 控制器: {e}"))?;
        if resp.status().as_u16() != 200 {
            return Err(format!(
                "OpenClash 控制器响应异常: HTTP {}",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }

    pub fn fetch_proxies(&self) -> Result<JsonValue, String> {
        let url = format!("{}/proxies", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
            .map_err(|e| format!("拉取 /proxies 失败: {e}"))?;
        if resp.status().as_u16() != 200 {
            return Err(format!("/proxies 返回 HTTP {}", resp.status().as_u16()));
        }
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("读取 /proxies 响应失败: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("解析 /proxies JSON 失败: {e}"))
    }

    pub fn discover_probe_slots(&self, proxies_root: &JsonValue) -> Vec<ProbeSlot> {
        let map = proxies_root.get("proxies").and_then(JsonValue::as_object);
        let mut slots = Vec::new();
        for idx in 0..PROBE_SLOTS {
            let gname = probe_group_name(idx);
            let port = probe_slot_port(idx);
            let group_ok = map.is_some_and(|m| m.contains_key(&gname));
            if group_ok && is_loopback_port_open(port) {
                slots.push(ProbeSlot {
                    group_name: gname,
                    port,
                });
            }
        }
        // 兼容升级过渡期：若仅存在旧单槽「质量检测」+ 17899
        if slots.is_empty() {
            let legacy_port = PROBE_BASE_PORT + (PROBE_SLOTS as u16) - 1; // 17899
            let legacy_ok = map.is_some_and(|m| m.contains_key(PROBE_GROUP_PREFIX));
            if legacy_ok && is_loopback_port_open(legacy_port) {
                slots.push(ProbeSlot {
                    group_name: PROBE_GROUP_PREFIX.to_string(),
                    port: legacy_port,
                });
            }
        }
        slots
    }

    pub fn discover_target_nodes(&self, proxies_root: &JsonValue) -> Vec<DiscoveredNode> {
        let Some(all_map) = proxies_root.get("proxies").and_then(JsonValue::as_object) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        let mut covered = std::collections::HashSet::new();
        for spec in TARGET_REGIONS {
            let Some(members) = all_map
                .get(spec.manual_group)
                .and_then(|g| g.get("all"))
                .and_then(JsonValue::as_array)
            else {
                continue;
            };

            let mut real: Vec<String> = Vec::new();
            for m in members {
                let Some(nm) = m.as_str() else { continue };
                if nm == "DIRECT" || nm == "REJECT" || is_info_node(nm) {
                    continue;
                }
                let Some(obj) = all_map.get(nm) else { continue };
                // 叶节点没有子成员数组 "all"
                if obj.get("all").is_some_and(|v| !v.is_null()) {
                    continue;
                }
                real.push(nm.to_string());
            }

            let formal: Vec<String> = real
                .iter()
                .filter(|nm| !nm.contains("实验性"))
                .cloned()
                .collect();
            let chosen = if !formal.is_empty() { formal } else { real };

            for nm in chosen {
                covered.insert(nm.clone());
                out.push(DiscoveredNode {
                    region: spec.region.to_string(),
                    manual_group: spec.manual_group.to_string(),
                    auto_group: spec.auto_group.to_string(),
                    ai_group: spec.ai_group.map(ToString::to_string),
                    name: nm,
                });
            }
        }

        // 兜底发现未归入 6 大核心地区的有效叶节点（如自建泰国、欧洲节点等），展示在质量看板「其他」分类中
        let mut other_real: Vec<String> = Vec::new();
        for (nm, obj) in all_map {
            if covered.contains(nm) || nm == "DIRECT" || nm == "REJECT" || nm == "GLOBAL" || is_info_node(nm) {
                continue;
            }
            if obj.get("all").is_some_and(|v| !v.is_null()) {
                continue;
            }
            let ptype = obj.get("type").and_then(JsonValue::as_str).unwrap_or("");
            if matches!(
                ptype,
                "" | "Direct" | "Reject" | "RejectDrop" | "Compatible" | "Pass" | "Dns"
                    | "Selector" | "URLTest" | "Fallback" | "LoadBalance" | "Relay"
            ) {
                continue;
            }
            other_real.push(nm.clone());
        }
        other_real.sort();
        let other_formal: Vec<String> = other_real
            .iter()
            .filter(|nm| !nm.contains("实验性"))
            .cloned()
            .collect();
        let other_chosen = if !other_formal.is_empty() {
            other_formal
        } else {
            other_real
        };
        for nm in other_chosen {
            out.push(DiscoveredNode {
                region: crate::sandbox::OTHER_REGION.to_string(),
                manual_group: crate::sandbox::OTHER_MANUAL_GROUP.to_string(),
                auto_group: String::new(),
                ai_group: None,
                name: nm,
            });
        }
        out
    }

    pub fn group_delay(
        &self,
        group_name: &str,
        test_url: &str,
        expected: Option<u16>,
        timeout_ms: u32,
    ) -> HashMap<String, u32> {
        let enc_g = urlencoding::encode(group_name);
        let enc_u = urlencoding::encode(test_url);
        let url = match expected {
            Some(code) => format!(
                "{}/group/{}/delay?url={}&expected={}&timeout={}",
                self.base_url, enc_g, enc_u, code, timeout_ms
            ),
            None => format!(
                "{}/group/{}/delay?url={}&timeout={}",
                self.base_url, enc_g, enc_u, timeout_ms
            ),
        };
        let mut out = HashMap::new();
        let Ok(mut resp) = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
        else {
            return out;
        };
        if resp.status().as_u16() != 200 {
            return out;
        }
        let Ok(text) = resp.body_mut().read_to_string() else {
            return out;
        };
        if let Ok(JsonValue::Object(map)) = serde_json::from_str::<JsonValue>(&text) {
            if map.contains_key("message") {
                return out;
            }
            for (k, v) in map {
                if let Some(ms) = v.as_u64() {
                    if ms > 0 {
                        out.insert(k, ms as u32);
                    }
                }
            }
        }
        out
    }

    pub fn single_node_delay(
        &self,
        node_name: &str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Option<u32> {
        let enc_n = urlencoding::encode(node_name);
        let enc_u = urlencoding::encode(test_url);
        let url = format!(
            "{}/proxies/{}/delay?url={}&timeout={}",
            self.base_url, enc_n, enc_u, timeout_ms
        );
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
            .ok()?;
        if resp.status().as_u16() != 200 {
            return None;
        }
        let text = resp.body_mut().read_to_string().ok()?;
        let v: JsonValue = serde_json::from_str(&text).ok()?;
        v.get("delay")
            .and_then(JsonValue::as_u64)
            .filter(|&d| d > 0)
            .map(|d| d as u32)
    }

    pub fn switch_group(&self, group_name: &str, target_node: &str) -> bool {
        let enc_g = urlencoding::encode(group_name);
        let url = format!("{}/proxies/{}", self.base_url, enc_g);
        let body = serde_json::json!({ "name": target_node }).to_string();
        let Ok(resp) = self
            .agent
            .put(&url)
            .header("Authorization", &self.auth_header)
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
        else {
            return false;
        };
        let code = resp.status().as_u16();
        (200..300).contains(&code)
    }

    pub fn build_proxy_url(&self, port: u16) -> String {
        match &self.proxy_auth {
            Some(auth) if !auth.is_empty() => {
                if let Some((u, p)) = auth.split_once(':') {
                    format!(
                        "http://{}:{}@127.0.0.1:{}",
                        urlencoding::encode(u),
                        urlencoding::encode(p),
                        port
                    )
                } else {
                    format!("http://{}@127.0.0.1:{}", urlencoding::encode(auth), port)
                }
            }
            _ => format!("http://127.0.0.1:{port}"),
        }
    }
}

pub fn is_loopback_port_open(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}
