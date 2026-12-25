use crate::config::{now_unix, ResponseTarget};
use crate::model::IpQuality;
use crate::stability::WebProbe;
use serde_json::Value as JsonValue;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Proxy};

const UA: &str = "FlClash/0.9.5";

#[derive(Debug, Clone, Default)]
pub struct ExitIpInfo {
    pub ip: String,
    pub cc: String,
    pub aso: String,
}

pub fn build_proxied_agent(proxy_url: &str, timeout_secs: u64) -> Result<Agent, String> {
    let proxy = Proxy::new(proxy_url).map_err(|e| format!("代理配置无效: {e}"))?;
    let crypto = Arc::new(rustls_rustcrypto::provider());
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(crypto)
        .build();

    Ok(Agent::config_builder()
        .proxy(Some(proxy))
        .tls_config(tls)
        .max_idle_connections(0)
        .max_idle_connections_per_host(0)
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build()
        .new_agent())
}

/// Measure a fresh GET through the selected loopback slot. Timing ends after
/// status/headers, including proxy setup and TLS. No response body is downloaded.
pub fn probe_web(agent: &Agent, target: ResponseTarget) -> Option<WebProbe> {
    let url = target.url()?;
    let ms = measure_204(agent, url);
    Some(WebProbe { target, at: now_unix(), ms })
}

fn measure_204(agent: &Agent, url: &str) -> u32 {
    let start = Instant::now();
    let result = agent.get(url)
        .header("User-Agent", UA)
        .header("Connection", "close")
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .call();
    if result.is_ok_and(|r| r.status().as_u16() == 204) {
        start.elapsed().as_millis().clamp(1, u32::MAX as u128) as u32
    } else {
        0
    }
}

fn fetch_text(agent: &Agent, url: &str) -> Option<(u16, String)> {
    let mut resp = agent
        .get(url)
        .header("User-Agent", UA)
        .header("Connection", "close")
        .call()
        .ok()?;
    let code = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().ok()?;
    Some((code, body))
}

pub fn is_valid_ip_literal(s: &str) -> bool {
    s.parse::<std::net::IpAddr>().is_ok()
}

pub fn probe_exit_ip(agent: &Agent) -> Option<ExitIpInfo> {
    // 1. api.ipify.org（最快、最稳）
    if let Some((200, body)) = fetch_text(agent, "https://api.ipify.org?format=json") {
        if let Ok(v) = serde_json::from_str::<JsonValue>(&body) {
            if let Some(ip) = v.get("ip").and_then(JsonValue::as_str) {
                let ip = ip.trim();
                if is_valid_ip_literal(ip) {
                    return Some(ExitIpInfo {
                        ip: ip.to_string(),
                        cc: String::new(),
                        aso: String::new(),
                    });
                }
            }
        }
    }

    // 2. ident.me/json（带 cc/aso）
    if let Some((200, body)) = fetch_text(agent, "https://ident.me/json") {
        if let Ok(v) = serde_json::from_str::<JsonValue>(&body) {
            if let Some(ip) = v.get("ip").and_then(JsonValue::as_str) {
                let ip = ip.trim();
                if is_valid_ip_literal(ip) {
                    return Some(ExitIpInfo {
                        ip: ip.to_string(),
                        cc: v
                            .get("cc")
                            .and_then(JsonValue::as_str)
                            .unwrap_or("")
                            .to_string(),
                        aso: v
                            .get("aso")
                            .and_then(JsonValue::as_str)
                            .unwrap_or("")
                            .to_string(),
                    });
                }
            }
        }
    }

    // 3. api.ip.sb/ip
    if let Some((200, body)) = fetch_text(agent, "https://api.ip.sb/ip") {
        let ip = body.trim();
        if is_valid_ip_literal(ip) {
            return Some(ExitIpInfo {
                ip: ip.to_string(),
                cc: String::new(),
                aso: String::new(),
            });
        }
    }

    // 4. ifconfig.me/ip
    if let Some((200, body)) = fetch_text(agent, "https://ifconfig.me/ip") {
        let ip = body.trim();
        if is_valid_ip_literal(ip) {
            return Some(ExitIpInfo {
                ip: ip.to_string(),
                cc: String::new(),
                aso: String::new(),
            });
        }
    }

    None
}

fn map_company_type(raw: Option<&str>) -> Option<&'static str> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "isp" | "residential" => Some("residential"),
        "business" | "education" | "government" | "banking" => Some("business"),
        "hosting" => Some("hosting"),
        "mobile" | "cellular" => Some("mobile"),
        _ => None,
    }
}

pub fn parse_iplocate(ip: &str, body: &str) -> Option<IpQuality> {
    let v: JsonValue = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    if obj.get("ip").is_none() || obj.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    let co_type = obj
        .get("company")
        .and_then(|c| c.get("type"))
        .and_then(JsonValue::as_str);
    let asn_type = obj
        .get("asn")
        .and_then(|a| a.get("type"))
        .and_then(JsonValue::as_str);
    let dec = map_company_type(co_type).or_else(|| map_company_type(asn_type));

    let priv_obj = obj.get("privacy").and_then(JsonValue::as_object);
    let is_hosting = priv_obj
        .and_then(|p| p.get("is_hosting"))
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let ip_type = if is_hosting || dec == Some("hosting") {
        "hosting"
    } else {
        dec?
    };

    let org = obj
        .get("company")
        .and_then(|c| c.get("name"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("asn")
                .and_then(|a| a.get("name"))
                .and_then(JsonValue::as_str)
        })
        .unwrap_or("")
        .to_string();

    Some(IpQuality {
        ip: ip.to_string(),
        source: "ipLocate".into(),
        ip_type: ip_type.into(),
        inferred: false,
        organization: org,
        country: obj
            .get("country_code")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        is_proxy: priv_obj
            .and_then(|p| p.get("is_proxy"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_vpn: priv_obj
            .and_then(|p| p.get("is_vpn"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_tor: priv_obj
            .and_then(|p| p.get("is_tor"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_abuser: priv_obj
            .and_then(|p| p.get("is_abuser"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        checked_at: 0,
    })
}

pub fn parse_ipapi_is(ip: &str, body: &str) -> Option<IpQuality> {
    let v: JsonValue = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    if obj.get("ip").is_none() || obj.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    let co_type = obj
        .get("company")
        .and_then(|c| c.get("type"))
        .and_then(JsonValue::as_str);
    let asn_type = obj
        .get("asn")
        .and_then(|a| a.get("type"))
        .and_then(JsonValue::as_str);
    let dec = map_company_type(co_type).or_else(|| map_company_type(asn_type));

    let is_dc = obj
        .get("is_datacenter")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let is_mob = obj
        .get("is_mobile")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);

    let ip_type = if is_dc || dec == Some("hosting") {
        "hosting"
    } else if is_mob {
        "mobile"
    } else {
        dec?
    };

    let org = obj
        .get("company")
        .and_then(|c| c.get("name"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("asn")
                .and_then(|a| a.get("org"))
                .and_then(JsonValue::as_str)
        })
        .unwrap_or("")
        .to_string();

    Some(IpQuality {
        ip: ip.to_string(),
        source: "ipApiIs".into(),
        ip_type: ip_type.into(),
        inferred: false,
        organization: org,
        country: obj
            .get("location")
            .and_then(|l| l.get("country_code"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        is_proxy: obj
            .get("is_proxy")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_vpn: obj
            .get("is_vpn")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_tor: obj
            .get("is_tor")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_abuser: obj
            .get("is_abuser")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        checked_at: 0,
    })
}

pub fn parse_proxycheck(ip: &str, body: &str) -> Option<IpQuality> {
    let v: JsonValue = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    let st = obj.get("status").and_then(JsonValue::as_str)?;
    if st != "ok" && st != "warning" {
        return None;
    }
    let rec = obj.get(ip)?.as_object()?;
    let nt = rec
        .get("network")
        .and_then(|n| n.get("type"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let det = rec.get("detections").and_then(JsonValue::as_object);
    let hosting_flag = det
        .and_then(|d| d.get("hosting"))
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);

    let ip_type = if hosting_flag || nt.eq_ignore_ascii_case("Hosting") {
        "hosting"
    } else if nt.eq_ignore_ascii_case("Wireless") {
        "mobile"
    } else if nt.eq_ignore_ascii_case("Residential") {
        "residential"
    } else if nt.eq_ignore_ascii_case("Business") {
        "business"
    } else {
        return None;
    };

    Some(IpQuality {
        ip: ip.to_string(),
        source: "proxyCheck".into(),
        ip_type: ip_type.into(),
        inferred: false,
        organization: rec
            .get("network")
            .and_then(|n| n.get("organisation"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        country: String::new(),
        is_proxy: det
            .and_then(|d| d.get("proxy"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_vpn: det
            .and_then(|d| d.get("vpn"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_tor: det
            .and_then(|d| d.get("tor"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_abuser: false,
        checked_at: 0,
    })
}

pub fn parse_ipquery(ip: &str, body: &str) -> Option<IpQuality> {
    let v: JsonValue = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    let risk = obj.get("risk")?.as_object()?;
    let explicit = if risk
        .get("is_datacenter")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        Some("hosting")
    } else if risk
        .get("is_mobile")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        Some("mobile")
    } else {
        None
    };

    Some(IpQuality {
        ip: ip.to_string(),
        source: "ipQuery".into(),
        ip_type: explicit.unwrap_or("residential").into(),
        inferred: explicit.is_none(),
        organization: obj
            .get("isp")
            .and_then(|i| i.get("org").or_else(|| i.get("isp")))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        country: obj
            .get("location")
            .and_then(|l| l.get("country_code"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        is_proxy: risk
            .get("is_proxy")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_vpn: risk
            .get("is_vpn")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_tor: risk
            .get("is_tor")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_abuser: false,
        checked_at: 0,
    })
}

pub fn parse_ipapi_com(ip: &str, body: &str) -> Option<IpQuality> {
    let v: JsonValue = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    if obj.get("status").and_then(JsonValue::as_str) != Some("success") {
        return None;
    }
    let explicit = if obj
        .get("hosting")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        Some("hosting")
    } else if obj
        .get("mobile")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        Some("mobile")
    } else {
        None
    };

    Some(IpQuality {
        ip: ip.to_string(),
        source: "ipApiCom".into(),
        ip_type: explicit.unwrap_or("residential").into(),
        inferred: explicit.is_none(),
        organization: obj
            .get("org")
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| obj.get("isp").and_then(JsonValue::as_str))
            .unwrap_or("")
            .to_string(),
        country: obj
            .get("countryCode")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string(),
        is_proxy: obj
            .get("proxy")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false),
        is_vpn: false,
        is_tor: false,
        is_abuser: false,
        checked_at: 0,
    })
}

/// 完整 6 源（出口 IP 探测 + 5 质量源，以完整 4 项风险的 ipLocate / ipApiIs 为首选）
/// 调用方应先将当前槽位切换到被测节点自身；若 ipLocate 偶发 429，支持用 switch_alt 切换备用健康节点重试。
pub fn query_ip_quality_multi_source<F>(
    agent: &Agent,
    ip: &str,
    mut switch_alt: F,
) -> Option<IpQuality>
where
    F: FnMut() -> bool,
{
    let enc_ip = urlencoding::encode(ip);
    let mut fallback: Option<IpQuality> = None;

    // Source 1: ipLocate（完整 4 项风险 + 精确类型）
    let loc_url = format!("https://iplocate.io/api/lookup/{enc_ip}");
    if let Some((200, body)) = fetch_text(agent, &loc_url) {
        if let Some(q) = parse_iplocate(ip, &body) {
            return Some(q);
        }
    }

    // Source 2: ipApiIs（纯 Rust rustls TLS 1.3 直通，同样带完整 4 项风险 + 精确类型）
    let apiis_url = format!("https://api.ipapi.is/?q={enc_ip}");
    if let Some((200, body)) = fetch_text(agent, &apiis_url) {
        if let Some(q) = parse_ipapi_is(ip, &body) {
            return Some(q);
        }
    }

    // 若自身出口偶发 429，切换 1 个备用健康节点再试 ipLocate + ipApiIs
    if switch_alt() {
        if let Some((200, body)) = fetch_text(agent, &loc_url) {
            if let Some(q) = parse_iplocate(ip, &body) {
                return Some(q);
            }
        }
        if let Some((200, body)) = fetch_text(agent, &apiis_url) {
            if let Some(q) = parse_ipapi_is(ip, &body) {
                return Some(q);
            }
        }
    }

    // Source 3: proxyCheck
    let pc_url = format!("https://proxycheck.io/v3/{enc_ip}");
    if let Some((200, body)) = fetch_text(agent, &pc_url) {
        if let Some(q) = parse_proxycheck(ip, &body) {
            return Some(q);
        }
    }

    // Source 4: ipQuery
    let iq_url = format!("https://api.ipquery.io/{enc_ip}?format=json");
    if let Some((200, body)) = fetch_text(agent, &iq_url) {
        if let Some(q) = parse_ipquery(ip, &body) {
            if !q.inferred {
                return Some(q);
            }
            fallback.get_or_insert(q);
        }
    }

    // Source 5: ip-api.com
    let com_url = format!(
        "http://ip-api.com/json/{enc_ip}?fields=status,countryCode,isp,org,mobile,proxy,hosting"
    );
    if let Some((200, body)) = fetch_text(agent, &com_url) {
        if let Some(q) = parse_ipapi_com(ip, &body) {
            if !q.inferred {
                return Some(q);
            }
            fallback.get_or_insert(q);
        }
    }

    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iplocate_residential_and_abuser() {
        let sg_res = r#"{"ip":"219.74.226.106","country_code":"SG","company":{"name":"SingNET Broadband","type":"isp"},"asn":{"type":"isp"},"privacy":{"is_abuser":false,"is_hosting":false,"is_proxy":false,"is_tor":false,"is_vpn":false}}"#;
        let q1 = parse_iplocate("219.74.226.106", sg_res).unwrap();
        assert_eq!(q1.ip_type, "residential");
        assert!(!q1.is_abuser);
        assert_eq!(q1.organization, "SingNET Broadband");

        let sg_dc = r#"{"ip":"103.142.140.58","country_code":"SG","company":{"name":"Zhuhai FuYuanLeYu","type":"hosting"},"privacy":{"is_abuser":true,"is_hosting":true,"is_proxy":false,"is_tor":false,"is_vpn":false}}"#;
        let q2 = parse_iplocate("103.142.140.58", sg_dc).unwrap();
        assert_eq!(q2.ip_type, "hosting");
        assert!(q2.is_abuser);

        // 429 错误响应必须返回 None
        let rate_err = r#"{"error":"Rate limit exceeded."}"#;
        assert!(parse_iplocate("1.2.3.4", rate_err).is_none());
    }

    #[test]
    fn parses_ipapi_is_and_proxycheck_and_ipquery_and_ipapicom() {
        let ipapi = r#"{"ip":"23.132.124.133","is_datacenter":false,"is_mobile":false,"is_proxy":false,"is_vpn":false,"is_tor":false,"is_abuser":false,"company":{"name":"CoreNode Innovations LLC","type":"business"},"location":{"country_code":"US"}}"#;
        let qa = parse_ipapi_is("23.132.124.133", ipapi).unwrap();
        assert_eq!(qa.source, "ipApiIs");
        assert_eq!(qa.ip_type, "business");
        assert_eq!(qa.country, "US");

        let pc = r#"{"status":"ok","1.2.3.4":{"network":{"type":"Hosting","organisation":"CloudX"},"detections":{"hosting":true,"proxy":true,"vpn":false,"tor":false}}}"#;
        let qp = parse_proxycheck("1.2.3.4", pc).unwrap();
        assert_eq!(qp.ip_type, "hosting");
        assert!(qp.is_proxy);

        let iq = r#"{"isp":{"org":"ISP-A"},"location":{"country_code":"JP"},"risk":{"is_datacenter":false,"is_mobile":false,"is_proxy":false,"is_vpn":false,"is_tor":false}}"#;
        let qi = parse_ipquery("5.6.7.8", iq).unwrap();
        assert!(qi.inferred);

        let ic = r#"{"status":"success","countryCode":"HK","org":"Akari","hosting":true,"mobile":false,"proxy":false}"#;
        let qic = parse_ipapi_com("8.8.4.4", ic).unwrap();
        assert_eq!(qic.ip_type, "hosting");
        assert!(!qic.inferred);
    }

    #[test]
    fn fresh_get_times_headers_and_rejects_redirects_and_wrong_status() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/generate_204", listener.local_addr().unwrap());
        let agent = Agent::config_builder().proxy(None).build().new_agent();
        assert!(probe_web(&agent, ResponseTarget::Off).is_none());
        let server = std::thread::spawn(move || {
            for status in ["204 No Content", "302 Found", "200 OK"] {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut input = BufReader::new(&socket).lines().map(Result::unwrap);
                assert_eq!(input.next().unwrap(), "GET /generate_204 HTTP/1.1");
                assert!(input.any(|line| line.is_empty()));
                std::thread::sleep(Duration::from_millis(40));
                write!(socket, "HTTP/1.1 {status}\r\nLocation: /unexpected\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
            }
        });
        assert!(measure_204(&agent, &url) >= 30);
        assert_eq!(measure_204(&agent, &url), 0);
        assert_eq!(measure_204(&agent, &url), 0);
        server.join().unwrap();
        assert_eq!(measure_204(&agent, &url), 0);
    }
}
