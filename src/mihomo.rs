use crate::config::{PROBE_BASE_PORT, PROBE_SLOTS};
use crate::hook::{probe_group_name, probe_slot_port, PROBE_GROUP_PREFIX};
use crate::model::{is_info_node, quality_tier_region, DiscoveredNode, TARGET_REGIONS};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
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

pub(crate) fn uci_get(key: &str) -> Option<String> {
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
    // Depending on the launcher pidof reports the link or the executable.
    let mut pid = None;
    for name in ["clash", "clash_meta"] {
        let out = Command::new("pidof").arg(name).output().ok()?;
        for s in std::str::from_utf8(&out.stdout).ok()?.split_whitespace() {
            let id = s.parse::<u32>().ok()?;
            if id == 0 || pid.is_some_and(|prev| prev != id) {
                return None;
            }
            pid = Some(id);
        }
    }
    pid.map(|id| id.to_string())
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
            .proxy(None)
            .max_redirects(0)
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

    fn controller_config() -> Result<(String, String), String> {
        let port = uci_get("openclash.config.cn_port").unwrap_or_else(|| "9090".into());
        let port = port.parse::<u16>().ok().filter(|&p| p != 0)
            .ok_or("OpenClash 控制端口无效")?;
        let secret = uci_get("openclash.config.dashboard_password").unwrap_or_default();
        Ok((format!("http://127.0.0.1:{port}"), secret))
    }

    pub(crate) fn matches_controller(&self) -> bool {
        Self::controller_config().is_ok_and(|(url, secret)| {
            self.base_url == url && self.auth_header == format!("Bearer {secret}")
        })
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

        let (url, secret) = Self::controller_config()?;
        let proxy_auth = read_proxy_auth_from_running_yaml(&cfg_path);
        let client = Self::from_endpoint(url, secret, profile_name, proxy_auth);
        client.check_controller()?;
        Ok(client)
    }

    // The only write to /configs is a non-forcing PUT. Do not follow redirects,
    // expose the YAML in the request, or include controller response bodies in logs.
    pub(crate) fn reload_path(&self, path: &Path) -> Result<u16, String> {
        let local = self.base_url.strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.parse::<u16>().ok()).is_some_and(|p| p != 0);
        if !local || !path.is_absolute() {
            return Err("热重载只允许本机回环控制器及绝对路径".into());
        }
        let path = path.to_str().ok_or("运行配置路径编码无效")?;
        let body = serde_json::json!({"path": path}).to_string();
        let response = self.agent.put(format!("{}/configs?force=false", self.base_url))
            .header("Authorization", &self.auth_header)
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .send(body.as_bytes())
            .map_err(|_| "控制器热重载请求超时或连接失败")?;
        Ok(response.status().as_u16())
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
        self.read_view("proxies")
    }

    pub(crate) fn fetch_config(&self) -> Result<JsonValue, String> {
        self.read_view("configs")
    }

    fn read_view(&self, route: &str) -> Result<JsonValue, String> {
        let url = format!("{}/{route}", self.base_url);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
            .map_err(|e| format!("拉取 /{route} 失败: {e}"))?;
        if resp.status().as_u16() != 200 {
            return Err(format!("/{route} 返回 HTTP {}", resp.status().as_u16()));
        }
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("读取 /{route} 响应失败: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("解析 /{route} JSON 失败: {e}"))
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

        // The controller has already resolved provider filters. Only expand our
        // own tier groups. A separate fallback chain is not a source of members.
        let members_of = |name: &str, region: &str| {
            let group = all_map.get(name)?;
            if !matches!(group.get("type")?.as_str()?, "URLTest" | "Fallback") {
                return None;
            }
            let mut members = HashSet::new();
            for item in group.get("all")?.as_array()?.iter().filter_map(JsonValue::as_str) {
                if quality_tier_region(item) == Some(region) {
                    if let Some(tier) = all_map.get(item).filter(|v| v["type"] == "URLTest") {
                        if let Some(list) = tier["all"].as_array() {
                            members.extend(list.iter().filter_map(JsonValue::as_str));
                        }
                        continue;
                    }
                }
                members.insert(item);
            }
            Some(members)
        };
        let mut out = Vec::new();
        let mut covered = HashSet::new();
        // Discover paired groups from the running profile. A manual selector alone
        // must never turn an unrelated application group into a regional fallback.
        for (manual, group) in all_map {
            if group.get("type").and_then(JsonValue::as_str) != Some("Selector") {
                continue;
            }
            let Some(region) = manual.strip_suffix("节点").filter(|r| !r.is_empty()) else {
                continue;
            };
            let auto = format!("{region}-自动");
            let ai = format!("{region}-AI-自动");
            let regular = members_of(&auto, region);
            let ai_members = members_of(&ai, region);
            if regular.is_none() && ai_members.is_none()
                && !TARGET_REGIONS.iter().any(|s| s.manual_group == manual)
            {
                continue;
            }
            let Some(members) = group.get("all")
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
                    region: region.to_string(),
                    manual_group: manual.clone(),
                    auto_group: if regular.as_ref().is_some_and(|s| s.contains(nm.as_str())) {
                        auto.clone()
                    } else {
                        String::new()
                    },
                    ai_group: ai_members.as_ref().filter(|s| s.contains(nm.as_str())).map(|_| ai.clone()),
                    name: nm,
                });
            }
        }

        // 未归入地区组的有效叶节点也参与历史统计，保留在「其他」分类。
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
                if let Some(ms) = v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    out.insert(k, ms);
                }
            }
        }
        out
    }

    pub fn single_node_delay(
        &self,
        node_name: &str,
        test_url: &str,
        expected: Option<u16>,
        timeout_ms: u32,
    ) -> Option<u32> {
        let enc_n = urlencoding::encode(node_name);
        let enc_u = urlencoding::encode(test_url);
        let mut url = format!(
            "{}/proxies/{}/delay?url={}&timeout={}",
            self.base_url, enc_n, enc_u, timeout_ms
        );
        if let Some(code) = expected {
            url.push_str(&format!("&expected={code}"));
        }
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &self.auth_header)
            .call()
            .ok()?;
        match resp.status().as_u16() {
            200 => {}
            // The local Mihomo endpoint returns these for a failed URL
            // test or timeout. A missing node or controller error is unmeasured.
            503 | 504 => return Some(0),
            _ => return None,
        }
        let text = resp.body_mut().read_to_string().ok()?;
        let v: JsonValue = serde_json::from_str(&text).ok()?;
        v.get("delay")
            .and_then(JsonValue::as_u64)
            .and_then(|d| u32::try_from(d).ok())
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

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use crate::config::RegionStrategy;
    use crate::model::{build_order_document, ScoringPolicy, SpeedRunStats};

    #[test]
    fn arbitrary_region_is_discovered_and_applied_in_both_modes() {
        let client = MihomoClient::from_endpoint("http://127.0.0.1:1".into(), "test".into(), "p".into(), None);
        let root = serde_json::json!({"proxies":{
            "云外节点":{"type":"Selector","all":["line-a","line-b","DIRECT"]},
            "云外-自动":{"type":"URLTest","all":["line-a","line-b"]},
            "云外-AI-自动":{"type":"Fallback","all":["line-b","line-a"]},
            "服务-自动":{"type":"Selector","all":["line-a","line-b"]},
            "line-a":{"type":"Test"}, "line-b":{"type":"Test"}, "unpaired":{"type":"Test"}
        }});
        let found = client.discover_target_nodes(&root);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].auto_group, "云外-自动");
        assert_eq!(found[1].ai_group.as_deref(), Some("云外-AI-自动"));
        assert!(found[2].auto_group.is_empty());
        let yaml = r#"
proxies:
  - { name: line-a, type: test }
  - { name: line-b, type: test }
proxy-groups:
  - { name: 云外节点, type: select, proxies: [line-a, line-b] }
  - { name: 云外-自动, type: url-test, proxies: [line-a, line-b] }
  - { name: 云外-AI-自动, type: fallback, proxies: [line-b, line-a] }
  - { name: 服务-自动, type: select, proxies: [line-a, line-b] }
"#;
        let (_,sandbox) = crate::sandbox::prepare_sandbox_yaml(yaml, 12345, "test", &[12346]).unwrap();
        assert_eq!(sandbox[0].auto_group, "云外-自动");
        assert_eq!(sandbox[1].ai_group.as_deref(), Some("云外-AI-自动"));
        let mut order = build_order_document("p","now".into(),&found,&HashMap::new(),&HashMap::new(),None,
            ScoringPolicy::default(),0,0,0,0,SpeedRunStats::default());
        order.region_orders.get_mut("云外-自动").unwrap().reverse();
        let mut parsed:serde_yaml::Value = serde_yaml::from_str(yaml).unwrap();
        for _ in 0..2 {
            crate::hook::apply_quality_value(&mut parsed, Some(&order), true, RegionStrategy::WeightedFallback).unwrap();
            let groups = &parsed["proxy-groups"];
            assert_eq!(groups[0]["type"], "select");
            assert_eq!(groups[1]["type"], "fallback");
            assert_eq!(groups[1]["proxies"][0], "line-b");
            assert_eq!(groups[2]["proxies"][0], "line-a");
            assert_eq!(groups[3]["type"], "select");
        }
    }

    const LIMITED_GROUPS: &str = r#"
proxies:
  - { name: a, type: test }
  - { name: b, type: test }
  - { name: c, type: test }
  - { name: d, type: test }
proxy-groups:
  - { name: 云外节点, type: select, proxies: [a, b, c, d] }
  - { name: 云外-自动, type: url-test, proxies: [a, b] }
  - { name: 云外-AI-自动, type: fallback, proxies: [b] }
"#;

    fn limited_live() -> Vec<DiscoveredNode> {
        let client = MihomoClient::from_endpoint(
            "http://127.0.0.1:1".into(), "test".into(), "p".into(), None,
        );
        let root = serde_json::json!({"proxies":{
            "云外节点":{"type":"Selector","all":["a","b","c","d"]},
            "云外-自动":{"type":"Fallback","all":["云外-质量-T1","其他分组"]},
            "云外-质量-T1":{"type":"URLTest","all":["a","b"]},
            "其他分组":{"type":"URLTest","all":["c"]},
            "云外-AI-自动":{"type":"Fallback","all":["b"]},
            "a":{"type":"Test"}, "b":{"type":"Test"}, "c":{"type":"Test"}, "d":{"type":"Test"}
        }});
        client.discover_target_nodes(&root)
    }

    fn check_subsets(found: &[DiscoveredNode]) {
        assert_eq!(found.len(), 4);
        let auto: Vec<_> = found.iter().filter(|n| !n.auto_group.is_empty())
            .map(|n| n.name.as_str()).collect();
        let ai: Vec<_> = found.iter().filter(|n| n.ai_group.is_some())
            .map(|n| n.name.as_str()).collect();
        assert_eq!(auto, ["a", "b"]);
        assert_eq!(ai, ["b"]);
    }

    #[test]
    fn regression_live_uses_real_members_and_only_its_own_tiers() {
        check_subsets(&limited_live());
    }

    #[test]
    fn regression_sandbox_keeps_manual_only_nodes_out_of_rankings() {
        let (_, nodes) = crate::sandbox::prepare_sandbox_yaml(
            LIMITED_GROUPS, 12345, "test", &[12346],
        ).unwrap();
        check_subsets(&nodes);
    }

    fn stale_order() -> crate::model::OrderDocument {
        let mut order = build_order_document(
            "p", "now".into(), &limited_live(), &HashMap::new(), &HashMap::new(),
            None, ScoringPolicy::default(), 0, 0, 0, 0, SpeedRunStats::default(),
        );
        let stale: Vec<String> = ["c", "b", "a"].into_iter().map(String::from).collect();
        order.region_orders.insert("云外-自动".into(), stale.clone());
        order.ai.insert("云外-AI-自动".into(), stale);
        order.regions.insert("云外-自动".into(), vec![
            crate::model::TierGroup { tier: "T1".into(), rank: 1, nodes: vec!["b".into(), "a".into()] },
            crate::model::TierGroup { tier: "T3".into(), rank: 3, nodes: vec!["c".into()] },
        ]);
        order
    }

    #[test]
    fn regression_hook_restricts_old_report_and_preserves_new_members() {
        let order = stale_order();
        let mut yaml: serde_yaml::Value = serde_yaml::from_str(
            &LIMITED_GROUPS.replace("proxies: [a, b]", "proxies: [a, b, d]"),
        ).unwrap();
        let manual = yaml["proxy-groups"][0].clone();
        for _ in 0..2 {
            crate::hook::apply_quality_value(
                &mut yaml, Some(&order), true, RegionStrategy::WeightedFallback,
            ).unwrap();
            let groups = &yaml["proxy-groups"];
            assert_eq!(groups[0], manual);
            assert_eq!(groups[1]["proxies"], serde_yaml::to_value(["b", "a", "d"]).unwrap());
            assert_eq!(groups[2]["proxies"], serde_yaml::to_value(["b"]).unwrap());
        }
    }

    #[test]
    fn regression_lost_report_restores_all_dynamic_tier_members() {
        let order = stale_order();
        let mut yaml: serde_yaml::Value = serde_yaml::from_str(
            &LIMITED_GROUPS.replace("proxies: [a, b]", "proxies: [a, b, c]"),
        ).unwrap();
        crate::hook::apply_quality_value(
            &mut yaml, Some(&order), true, RegionStrategy::PurityFirst,
        ).unwrap();
        assert_eq!(yaml["proxy-groups"][1]["proxies"][0], "云外-质量-T1");
        for enabled in [false, true] {
            let mut restored = yaml.clone();
            for _ in 0..2 {
                crate::hook::apply_quality_value(
                    &mut restored, None, enabled, RegionStrategy::PurityFirst,
                ).unwrap();
                let group = &restored["proxy-groups"][1];
                assert_eq!(group["type"], "url-test");
                assert_eq!(group["proxies"], serde_yaml::to_value(["b", "a", "c"]).unwrap());
                assert!(!serde_yaml::to_string(&restored).unwrap().contains("云外-质量-"));
            }
        }
    }

    #[test]
    fn regression_hook_preserves_user_groups_and_mixed_fallbacks() {
        let order = stale_order();
        let yaml = format!("{}  - {{name: 云外-质量-自选, type: select, proxies: [a]}}\n",
            LIMITED_GROUPS.replace("fallback, proxies: [b]", "fallback, proxies: [b, 云外-质量-自选]"));
        let mut root: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        let original = root["proxy-groups"].clone();
        crate::hook::apply_quality_value(
            &mut root, Some(&order), true, RegionStrategy::WeightedFallback,
        ).unwrap();
        assert_eq!(root["proxy-groups"][2], original[2]);
        assert_eq!(root["proxy-groups"][3], original[3]);
    }

    #[test]
    fn regression_hook_refuses_to_overwrite_reserved_name_in_use() {
        let order = stale_order();
        let mut yaml = LIMITED_GROUPS.replace("proxies: [a, b]", "proxies: [a, b, c]");
        yaml.push_str("  - {name: 云外-质量-T1, type: select, proxies: [a]}\n");
        let mut root: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        let original = root["proxy-groups"].clone();
        assert!(crate::hook::apply_quality_value(
            &mut root, Some(&order), true, RegionStrategy::PurityFirst,
        ).is_err());
        assert_eq!(root["proxy-groups"], original);
    }

    #[test]
    fn regression_exclusions_survive_flat_and_tiered_rewrites() {
        let order = stale_order();
        let yaml = LIMITED_GROUPS
            .replace("url-test, proxies: [a, b]", "url-test, exclude-filter: 'd', proxies: [a, b, c, d]")
            .replace("fallback, proxies: [b]", "fallback, exclude-filter: 'c', proxies: [b, c]");
        for strategy in [RegionStrategy::WeightedFallback, RegionStrategy::PurityFirst] {
            let mut parsed: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
            crate::hook::apply_quality_value(&mut parsed, Some(&order), true, strategy).unwrap();
            let groups = &parsed["proxy-groups"];
            assert_eq!(groups[1]["exclude-filter"], "d");
            assert_eq!(groups[2]["exclude-filter"], "c");
            assert_eq!(groups[2]["proxies"], serde_yaml::to_value(["b"]).unwrap());
            assert!(!groups[1]["proxies"].as_sequence().unwrap().iter().any(|v| v == "d"));
            if strategy == RegionStrategy::PurityFirst {
                assert_eq!(groups[3]["name"], "云外-质量-T1");
                assert_eq!(groups[3]["exclude-filter"], "d");
            }
        }
    }

    #[test]
    fn regression_recover_tiers_without_racing_against_backup() {
        let order = stale_order();
        let mut yaml: serde_yaml::Value = serde_yaml::from_str(
            &LIMITED_GROUPS.replace("proxies: [a, b]", "proxies: [a, b, c]"),
        ).unwrap();
        crate::hook::apply_quality_value(
            &mut yaml, Some(&order), true, RegionStrategy::PurityFirst,
        ).unwrap();
        yaml["proxy-groups"][1]["proxies"].as_sequence_mut().unwrap()
            .push(serde_yaml::Value::String("备用".into()));
        yaml["proxy-groups"].as_sequence_mut().unwrap().push(
            serde_yaml::from_str("{name: 备用, type: url-test, proxies: [d]}").unwrap(),
        );
        for enabled in [false, true] {
            let mut restored = yaml.clone();
            crate::hook::apply_quality_value(
                &mut restored, None, enabled, RegionStrategy::PurityFirst,
            ).unwrap();
            let group = &restored["proxy-groups"][1];
            assert_eq!(group["type"], "fallback");
            assert_eq!(group["proxies"], serde_yaml::to_value(["b", "a", "c", "备用"]).unwrap());
        }
    }

    #[test]
    fn regression_filtered_groups_reject_members_from_stale_reports() {
        let order = stale_order();
        let input = LIMITED_GROUPS
            .replace("url-test, proxies: [a, b]", "url-test, include-all: true, filter: '(?i)^(?!c)[ab]$'")
            .replace("fallback, proxies: [b]", "fallback, include-all: true, filter: '(?<!a)^b$'");
        let (_, nodes) = crate::sandbox::prepare_sandbox_yaml(
            &input, 12345, "test", &[12346],
        ).unwrap();
        check_subsets(&nodes);
        let mut root: serde_yaml::Value = serde_yaml::from_str(&input).unwrap();
        crate::hook::apply_quality_value(
            &mut root, Some(&order), true, RegionStrategy::WeightedFallback,
        ).unwrap();
        assert_eq!(root["proxy-groups"][1]["proxies"], serde_yaml::to_value(["b", "a"]).unwrap());
        assert_eq!(root["proxy-groups"][2]["proxies"], serde_yaml::to_value(["b"]).unwrap());
        let unsupported = input.replace("(?<!a)^b$", "(");
        let mut root: serde_yaml::Value = serde_yaml::from_str(&unsupported).unwrap();
        let original = root["proxy-groups"][2].clone();
        crate::hook::apply_quality_value(
            &mut root, Some(&order), true, RegionStrategy::WeightedFallback,
        ).unwrap();
        assert_eq!(root["proxy-groups"][2], original);
    }
}
