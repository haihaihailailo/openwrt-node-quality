use super::*;
use crate::config::RegionStrategy;
use crate::mihomo::MihomoClient;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;

const SOURCE: &str = r#"# original settings stay in place
mixed-port: 7890
dns: { enable: true, enhanced-mode: fake-ip }
proxies:
- {name: alpha, type: ss}
- {name: beta, type: ss}
- {name: gamma, type: ss}
- {name: reserve, type: ss}
proxy-groups:
- {name: 星洲节点, type: select, proxies: [alpha, beta, gamma]}
- {name: 星洲-自动, type: fallback, proxies: [alpha, beta, gamma, second, last], url: 'https://example.org/test'}
- {name: 星洲-AI-自动, type: fallback, proxies: [beta, gamma, last]}
- {name: second, type: url-test, proxies: [reserve]}
- {name: last, type: fallback, proxies: [second, DIRECT]}
- {name: user, type: select, proxies: [second, 星洲-自动, last]}
rules:
- MATCH,user
"#;

fn doc() -> OrderDocument {
    serde_json::from_value(json!({
        "profile":"project", "updated_at":"now",
        "stats":{"total":4, "valid_quality":4}, "fingerprint":{"ai":{}, "regions":{}},
        "region_orders":{"星洲-自动":["beta", "alpha", "gamma"]},
        "regions":{}, "ai":{"星洲-AI-自动":["gamma", "beta"]}, "summary":[]
    })).unwrap()
}

// A synthetic controller view. The policy named "user" has a non-default choice.
fn view(raw: &str) -> Snapshot {
    let root: Value = serde_yaml::from_str(raw).unwrap();
    let mut entries = json!({});
    for g in root["proxy-groups"].as_array().unwrap() {
        let group = g["name"].as_str().unwrap();
        let kind = match g["type"].as_str().unwrap() {
            "select" => "Selector",
            "url-test" => "URLTest",
            "fallback" => "Fallback",
            _ => panic!("unknown fixture type"),
        };
        let mut members = g["proxies"].clone();
        if g["include-all"] == true { members = json!(["alpha", "beta", "gamma"]); }
        let now = if group == "user" { json!("星洲-自动") } else { members[0].clone() };
        entries[group] = json!({"type": kind, "all": members, "now": now});
    }
    Snapshot::read(&json!({"proxies": entries})).unwrap()
}

#[test]
fn queue_changes_are_compared_to_live_members_including_nonwinning_positions() {
    let live = view(SOURCE);
    let mut order = doc();
    let candidate = plan::build(SOURCE, &live, &order, RegionStrategy::WeightedFallback).unwrap();
    let value: Value = serde_yaml::from_str(&candidate.yaml).unwrap();
    let groups = &value["proxy-groups"];
    assert_eq!(groups[1]["proxies"], json!(["beta", "alpha", "gamma", "second", "last"]));
    assert_eq!(groups[2]["proxies"], json!(["gamma", "beta", "last"]));
    let old: Value = serde_yaml::from_str(SOURCE).unwrap();
    for i in [0, 3, 4, 5] { assert_eq!(groups[i], old["proxy-groups"][i]); }
    assert!(candidate.yaml.starts_with(SOURCE.split("proxy-groups:").next().unwrap()));
    assert!(candidate.yaml.ends_with("rules:\n- MATCH,user\n"));
    assert_eq!(view(&candidate.yaml), candidate.expected);
    // The same order, with new scores, needs no reload.
    order.updated_at = "later".into();
    let same = plan::build(&candidate.yaml, &candidate.expected, &order, RegionStrategy::WeightedFallback).unwrap();
    assert_eq!(same.yaml, candidate.yaml);
    order.region_orders.get_mut("星洲-自动").unwrap().swap(1, 2);
    let next = plan::build(&same.yaml, &same.expected, &order, RegionStrategy::WeightedFallback).unwrap();
    assert_ne!(next.expected, same.expected);
    assert_eq!(order.fingerprint, doc().fingerprint);
}

#[test]
fn native_latency_keeps_its_own_selection_while_ai_can_change() {
    let raw = SOURCE.replace("type: fallback, proxies: [alpha, beta, gamma, second, last]",
                             "type: url-test, proxies: [alpha, beta, gamma]");
    let n = plan::build(&raw, &view(&raw), &doc(), RegionStrategy::LatencyFirst).unwrap();
    let v: Value = serde_yaml::from_str(&n.yaml).unwrap();
    assert_eq!(v["proxy-groups"][1]["type"], "url-test");
    assert_eq!(v["proxy-groups"][1]["proxies"], json!(["alpha", "beta", "gamma"]));
    assert_eq!(v["proxy-groups"][2]["proxies"], json!(["gamma", "beta", "last"]));
}

#[test]
fn rejects_stale_members_duplicate_ranks_nested_boundaries_and_controller_drift() {
    let live = view(SOURCE);
    let reg = RegionStrategy::WeightedFallback;
    let mut order = doc();
    for group in [json!(["beta", "reserve", "alpha"]), json!(["alpha", "alpha", "gamma"]), json!(["beta", "gone"])] {
        order.region_orders.insert("星洲-自动".into(), serde_json::from_value(group).unwrap());
        assert!(plan::build(SOURCE, &live, &order, reg).is_err());
    }
    let mixed = SOURCE.replace("alpha, beta, gamma, second", "alpha, second, gamma, beta");
    assert!(plan::build(&mixed, &view(&mixed), &doc(), reg).is_err());
    let dynamic = SOURCE.replace("type: fallback, proxies: [alpha", "type: fallback, use: [outside], proxies: [alpha");
    assert!(plan::build(&dynamic, &view(&dynamic), &doc(), reg).is_err());
    let changed = SOURCE.replace("alpha, beta, gamma, second", "gamma, beta, alpha, second");
    assert!(plan::build(SOURCE, &view(&changed), &doc(), reg).is_err());
    assert!(plan::build("broken: [", &live, &doc(), reg).is_err());
}

#[test]
fn static_filtered_first_run_and_owned_tiers_preserve_backup_boundaries() {
    let raw = SOURCE.replace("type: fallback, proxies: [alpha, beta, gamma, second, last]",
        "type: url-test, include-all: true, filter: '^(alpha|beta|gamma)$'");
    let weighted = plan::build(&raw, &view(&raw), &doc(), RegionStrategy::WeightedFallback).unwrap();
    assert_eq!(weighted.expected, view(&weighted.yaml));
    let mut order = doc();
    order.regions = serde_json::from_value(json!({"星洲-自动":[
        {"tier":"T1", "rank":1, "nodes":["beta", "alpha"]},
        {"tier":"T2", "rank":2, "nodes":["gamma"]}
    ]})).unwrap();
    let tiered = plan::build(SOURCE, &view(SOURCE), &order, RegionStrategy::Balanced).unwrap();
    let v: Value = serde_yaml::from_str(&tiered.yaml).unwrap();
    assert_eq!(v["proxy-groups"][1]["proxies"], json!(["星洲-质量-T1", "gamma", "second", "last"]));
    assert_eq!(tiered.expected, view(&tiered.yaml));
    let repeated = plan::build(&tiered.yaml, &tiered.expected, &order, RegionStrategy::Balanced).unwrap();
    assert_eq!(repeated.yaml, tiered.yaml);
    let back = plan::build(&tiered.yaml, &tiered.expected, &order, RegionStrategy::WeightedFallback).unwrap();
    assert!(!back.yaml.contains("星洲-质量-"));
    assert_eq!(back.expected, view(&back.yaml));
}

#[test]
fn block_yaml_moves_only_original_lines_and_keeps_escapes_and_comments() {
    let raw = SOURCE.replace(
        "- {name: 星洲-自动, type: fallback, proxies: [alpha, beta, gamma, second, last], url: 'https://example.org/test'}",
        "- name: 星洲-自动\n  type: fallback\n  proxies:\n  - \"\\u0061lpha\" # A\n  - 'beta' # B\n  - gamma\n  - second\n  - last\n  # untouched\n  url: 'https://example.org/test'"
    );
    let mut order = doc();
    order.ai.clear();
    for text in [raw.clone(), raw.replace('\n', "\r\n")] {
        let plan = plan::build(&text, &view(&text), &order, RegionStrategy::WeightedFallback).unwrap();
        let mut expected: Vec<_> = text.split_inclusive('\n').collect();
        let first = expected.iter().position(|s| s.contains("# A")).unwrap();
        expected.swap(first, first + 1);
        assert_eq!(plan.yaml, expected.concat());
        assert_eq!(view(&plan.yaml), plan.expected);
    }
}

#[test]
fn one_purity_tier_stays_ahead_of_the_secondary_chain() {
    let mut order = doc();
    order.regions = serde_json::from_value(json!({"星洲-自动":[
        {"tier":"T2", "rank":2, "nodes":["gamma", "beta", "alpha"]}
    ]})).unwrap();
    let first = plan::build(SOURCE, &view(SOURCE), &order, RegionStrategy::PurityFirst).unwrap();
    let yaml: Value = serde_yaml::from_str(&first.yaml).unwrap();
    let outer = &yaml["proxy-groups"][1];
    assert_eq!(outer["type"], "fallback");
    assert_eq!(outer["proxies"], json!(["星洲-质量-T2", "second", "last"]));
    assert_eq!(first.expected, view(&first.yaml));
    let external = first.yaml.replace("hidden: true", "hidden: true\n  use: [external]");
    assert_ne!(external, first.yaml);
    assert!(plan::build(&external, &first.expected, &order, RegionStrategy::PurityFirst).is_err());
    order.regions.get_mut("星洲-自动").unwrap()[0].nodes.swap(0, 1);
    let same = plan::build(&first.yaml, &first.expected, &order, RegionStrategy::PurityFirst).unwrap();
    assert_eq!(same.yaml, first.yaml);
}

#[test]
fn live_routing_or_listener_overrides_block_activation() {
    let yaml = "mode: Rule\ntun: {enable: true}\nport: '8888'\nallow-lan: true\n";
    let initial = json!({"mode":"rule", "tun":{"enable": true}, "port":8888, "allow-lan": true});
    assert!(live::network_matches(yaml, &initial).is_ok());
    for (key, value) in [
        ("mode", json!("global")),
        ("port", json!(7777)),
        ("tun", json!({"enable": false})),
        ("allow-lan", json!(false)),
    ] {
        let mut changed = initial.clone();
        changed[key] = value;
        assert!(live::network_matches(yaml, &changed).is_err());
    }
    assert!(live::network_matches(yaml, &json!({})).is_err());
}

#[test]
fn unreachable_controller_does_not_trigger_blind_retries() {
    for fault in [Fault::NoChange, Fault::Unreachable, Fault::CoreChanged] {
        let sim = Sim::new(fault);
        let msg = sim.apply(&doc(), false).unwrap_err();
        assert_eq!(sim.calls.get(), 1);
        assert_eq!(read_regular(&sim.dir.join("running.yaml")).unwrap(), SOURCE);
        assert_eq!(read_regular(&sim.dir.join("report.json")).unwrap(), "old");
        assert_eq!(msg.contains("恢复未确认"), fault != Fault::NoChange);
    }
}

#[test]
fn concurrent_manual_choice_is_not_replaced_by_a_stale_selection() {
    let sim = Sim::new(Fault::NewChoice);
    assert!(sim.apply(&doc(), false).unwrap_err().contains("新的手选"));
    assert_eq!(sim.calls.get(), 2);
    assert_eq!(sim.live.borrow().selected["user"], "last");
    assert_eq!(read_regular(&sim.dir.join("running.yaml")).unwrap(), SOURCE);
    assert_eq!(read_regular(&sim.dir.join("report.json")).unwrap(), "old");
}

#[derive(Copy, Clone, PartialEq)]
enum Fault {
    None, Invalid, Reject, LostReply, Drift, Mismatch, RollbackRejected, SelectorReset,
    ReportError, RenameError, NoChange, Unreachable, CoreChanged, NewChoice,
}

struct Sim {
    dir: PathBuf,
    live: RefCell<Snapshot>,
    fault: Fault,
    calls: Cell<usize>,
    validations: Cell<usize>,
    checks_after_put: Cell<usize>,
}

impl Sim {
    fn new(fault: Fault) -> Self {
        static TEST_ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("nq-hot-{}-{}", std::process::id(), TEST_ID.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("running.yaml"), SOURCE).unwrap();
        fs::write(dir.join("report.json"), b"old").unwrap();
        Self {
            dir,
            live: RefCell::new(view(SOURCE)),
            fault,
            calls: Cell::new(0),
            validations: Cell::new(0),
            checks_after_put: Cell::new(0),
        }
    }

    fn apply(&self, order: &OrderDocument, force: bool) -> Result<bool, String> {
        let file = self.dir.join("running.yaml");
        let report = self.dir.join("report.json");
        let original = read_regular(&file)?;
        let before = self.snapshot()?;
        let plan = plan::build(&original, &before, order, RegionStrategy::WeightedFallback)?;
        Change {
            file: &file,
            original: &original,
            before: &before,
            report: &report,
            bytes: b"new",
            plan,
        }.apply(self, force)
    }

    fn lose_staged_report(&self) {
        for e in fs::read_dir(&self.dir).unwrap().flatten() {
            if fs::read(e.path()).unwrap() == b"new" {
                fs::remove_file(e.path()).unwrap();
                return;
            }
        }
        panic!("no staged report found");
    }

    fn assert_original(&self) {
        assert_eq!(read_regular(&self.dir.join("running.yaml")).unwrap(), SOURCE);
        assert_eq!(read_regular(&self.dir.join("report.json")).unwrap(), "old");
        assert_eq!(*self.live.borrow(), view(SOURCE));
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        if std::thread::panicking() { return; }
        for name in ["running.yaml", "report.json"] {
            fs::remove_file(self.dir.join(name)).unwrap();
        }
        fs::remove_dir(&self.dir).expect("transaction left temporary files");
    }
}

impl Control for Sim {
    fn current(&self) -> Result<(), String> {
        if self.fault == Fault::RenameError && self.calls.get() == 1 {
            let n = self.checks_after_put.get() + 1;
            self.checks_after_put.set(n);
            if n == 2 {
                // Last identity check, after verifying the staged bytes.
                self.lose_staged_report();
            }
        }
        if self.calls.get() > 0 && self.fault == Fault::CoreChanged {
            return Err("core changed".into());
        }
        Ok(())
    }

    fn check_network(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        if self.calls.get() > 0 && self.fault == Fault::Unreachable {
            return Err("offline".into());
        }
        Ok(self.live.borrow().clone())
    }

    fn select(&self, group: &str, name: &str) -> bool {
        self.live.borrow_mut().selected.insert(group.into(), name.into());
        true
    }
    fn validate(&self, path: &Path) -> Result<(), String> {
        self.validations.set(self.validations.get() + 1);
        assert_eq!(path.parent(), Some(self.dir.as_path()));
        assert!(serde_yaml::from_str::<Value>(&read_regular(path)?).is_ok());
        if self.fault == Fault::Invalid { return Err("invalid".into()); }
        if self.fault == Fault::Drift {
            fs::write(self.dir.join("running.yaml"), "concurrent edit").unwrap();
        }
        Ok(())
    }
    fn load(&self, path: &Path) -> Result<u16, String> {
        self.calls.set(self.calls.get() + 1);
        let first = self.calls.get() == 1;
        if first {
            // No exposure to an unverified order, even during the request.
            assert_eq!(read_regular(&self.dir.join("running.yaml"))?, SOURCE);
            assert_eq!(read_regular(&self.dir.join("report.json"))?, "old");
            if self.fault == Fault::Reject { return Ok(400); }
            if self.fault == Fault::NoChange { return Err("timeout".into()); }
        } else if !matches!(self.fault, Fault::None | Fault::SelectorReset) {
            assert_eq!(path, self.dir.join("running.yaml"));
            if self.fault == Fault::RollbackRejected { return Ok(500) }
        }
        let mut live = view(&read_regular(path)?);
        if self.fault == Fault::NewChoice {
            live.selected.insert("user".into(), "last".into());
        }
        if first {
            match self.fault {
                Fault::Mismatch | Fault::RollbackRejected => {
                    let raw = read_regular(path)?.replace("last", "unexpected");
                    live = view(&raw);
                }
                Fault::SelectorReset => {
                    live.selected.insert("user".into(), "second".into());
                }
                Fault::ReportError => self.lose_staged_report(),
                _ => ()
            }
        }
        *self.live.borrow_mut() = live;
        if first && matches!(self.fault, Fault::LostReply | Fault::Unreachable) {
            return Err("timeout".into());
        }
        Ok(204)
    }
}

#[test]
fn publish_after_verification_only_and_preserve_manual_selection() {
    for fault in [Fault::None, Fault::SelectorReset] {
        let sim = Sim::new(fault);
        assert!(sim.apply(&doc(), false).unwrap());
        let installed = read_regular(&sim.dir.join("running.yaml")).unwrap();
        assert_ne!(installed, SOURCE);
        assert_eq!(view(&installed), *sim.live.borrow());
        assert_eq!(sim.live.borrow().selected["user"], "星洲-自动");
        assert_eq!(read_regular(&sim.dir.join("report.json")).unwrap(), "new");
        assert!(!sim.apply(&doc(), false).unwrap());
        assert_eq!(sim.calls.get(), 1);
        assert_eq!(sim.validations.get(), 1);
        assert!(sim.apply(&doc(), true).unwrap());
        assert_eq!(sim.calls.get(), 2);
    }
}

#[test]
fn invalid_candidate_or_rejected_request_keeps_original_files() {
    for fault in [Fault::Invalid, Fault::Reject] {
        let sim = Sim::new(fault);
        assert!(sim.apply(&doc(), false).is_err());
        assert_eq!(sim.calls.get(), usize::from(fault == Fault::Reject));
        sim.assert_original();
    }
}

#[test]
fn timeout_after_apply_wrong_members_or_incomplete_report_roll_back_without_restart() {
    for fault in [Fault::LostReply, Fault::Mismatch, Fault::ReportError, Fault::RenameError] {
        let sim = Sim::new(fault);
        let error = sim.apply(&doc(), false).unwrap_err();
        assert!(error.contains("已核实原配置"), "{error}");
        if fault == Fault::RenameError {
            assert!(error.contains("原子替换失败"));
        }
        assert_eq!(sim.calls.get(), 2);
        sim.assert_original();
    }
}

#[test]
fn concurrent_edit_and_failed_rollback_are_not_hidden_or_overwritten() {
    let edited = Sim::new(Fault::Drift);
    assert!(edited.apply(&doc(), false).is_err());
    assert_eq!(read_regular(&edited.dir.join("running.yaml")).unwrap(), "concurrent edit");
    assert_eq!(edited.calls.get(), 0);
    let broken = Sim::new(Fault::RollbackRejected);
    let msg = broken.apply(&doc(), false).unwrap_err();
    assert!(msg.contains("恢复未确认"));
    assert_eq!(broken.calls.get(), 2);
    assert_eq!(read_regular(&broken.dir.join("running.yaml")).unwrap(), SOURCE);
    assert_eq!(read_regular(&broken.dir.join("report.json")).unwrap(), "old");
}

#[test]
fn an_unrestorable_original_is_preserved_for_manual_recovery() {
    let sim = Sim::new(Fault::None);
    let target = sim.dir.join("running.yaml");
    let backup = Stage::new(&target, SOURCE.as_bytes()).unwrap();
    let copy = backup.0.clone();
    fs::write(&target, "concurrent change").unwrap();
    let msg = backup.restore(&target, b"candidate").unwrap_err();
    assert!(msg.contains("原配置保留在"));
    assert_eq!(read_regular(&copy).unwrap(), SOURCE);
    assert_eq!(read_regular(&target).unwrap(), "concurrent change");
    fs::remove_file(copy).unwrap();
}

#[test]
fn disabled_and_sandbox_runs_only_save_reports_even_when_forced() {
    let mut cfg = AppConfig::default();
    assert!(requested(&cfg, false));
    assert!(!requested(&cfg, true));
    cfg.auto_reload = false;
    assert!(!requested(&cfg, false));
    cfg.auto_reload = true;
    cfg.enabled = false;
    assert!(!requested(&cfg, false));
    let sim = Sim::new(Fault::None);
    let p = Paths { base_dir: sim.dir.clone(), log_file: sim.dir.join("log"), lock_dir: sim.dir.join("lock"),
        state_file: sim.dir.join("state"), oc_config_dir: sim.dir.join("profiles") };
    let d = doc();
    assert_eq!(publish(&p, &AppConfig::default(), &d, None, true).unwrap(), None);
    assert_eq!(crate::hook::load_order(&p, &d.profile).unwrap().region_orders, d.region_orders);
    sim.assert_original();
    fs::remove_file(p.order_file(&d.profile)).unwrap();
    fs::remove_dir(p.orders_dir()).unwrap();
}

#[test]
fn controller_request_is_nonforcing_local_and_never_follows_a_redirect() {
    let listen = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listen.local_addr().unwrap());
    let dst = std::env::temp_dir().join("测试.yaml");
    let check = dst.clone();
    let server = std::thread::spawn(move || {
        for status in ["204 No Content", "400 Bad Request", "302 Found"] {
            let (mut socket, _) = listen.accept().unwrap();
            socket.set_read_timeout(Some(std::time::Duration::from_secs(4))).unwrap();
            let mut input = BufReader::new(&socket);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            assert_eq!(line, "PUT /configs?force=false HTTP/1.1\r\n");
            let mut len = 0usize;
            let mut auth = false;
            loop {
                line.clear();
                assert!(input.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" { break }
                if let Some((key, value)) = line.split_once(':') {
                    if key.eq_ignore_ascii_case("content-length") { len = value.trim().parse().unwrap() }
                    if key.eq_ignore_ascii_case("authorization") { auth = value.trim() == "Bearer fixture" }
                }
            }
            assert!(auth && len > 0 && len < 4096);
            let mut bytes = vec![0; len];
            input.read_exact(&mut bytes).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), json!({"path": check}));
            write!(socket, "HTTP/1.1 {status}\r\nLocation: /unexpected\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
        }
    });
    let client = MihomoClient::from_endpoint(endpoint, "fixture".into(), "p".into(), None);
    for code in [204, 400, 302] {
        assert_eq!(client.reload_path(&dst).unwrap(), code);
    }
    server.join().unwrap();
    let foreign = MihomoClient::from_endpoint("http://example.invalid:9090".into(), String::new(), "p".into(), None);
    assert!(foreign.reload_path(&dst).is_err());
    assert!(client.reload_path(Path::new("relative.yaml")).is_err());
}
