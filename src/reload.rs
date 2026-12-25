//! Bounded, non-forcing activation. Keep the running YAML and previous order
//! on disk until the new queues have actually been observed on the controller.
mod live;
mod plan;

#[cfg(test)]
mod tests;
pub(crate) use live::Active;
use plan::Snapshot;
use crate::config::{atomic_write, AppConfig, Paths};
use crate::model::{OrderDocument, MAX_ORDER_BYTES};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_RUNTIME: u64 = 8 * 1024 * 1024;

trait Control {
    fn current(&self) -> Result<(), String>;
    fn bound(&self) -> Result<(), String> { self.current() }
    fn snapshot(&self) -> Result<Snapshot, String>;
    fn validate(&self, candidate: &Path) -> Result<(), String>;
    fn check_network(&self, raw: &str) -> Result<(), String>;
    fn load(&self, file: &Path) -> Result<u16, String>;
    fn select(&self, group: &str, name: &str) -> bool;
}

fn read_regular(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "无法核实运行文件")?;
    if !meta.is_file() || meta.len() > MAX_RUNTIME {
        return Err("运行配置不是普通文件或超过 8 MiB".into());
    }
    let mut data = String::new();
    fs::File::open(path).and_then(|f| f.take(MAX_RUNTIME + 1).read_to_string(&mut data))
        .map_err(|_| "读取运行配置失败")?;
    if data.len() as u64 != meta.len() {
        return Err("读取期间运行文件已改变".into());
    }
    Ok(data)
}

// Siblings allow atomic renames, without a separate backup directory or an
// accumulating copy of the subscription. Never open a pre-existing staging file.
struct Stage(PathBuf);

impl Stage {
    fn new(dst: &Path, bytes: &[u8]) -> Result<Self, String> {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let tmp = dst.with_file_name(format!(".nq-{}-{}.tmp", std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)));
        let mut opt = OpenOptions::new();
        opt.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opt.mode(0o600);
        }
        let mut file = opt.open(&tmp).map_err(|_| "无法暂存热重载文件")?;
        let staged = Self(tmp);
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| "热重载文件写入失败")?;
        #[cfg(unix)]
        if let Ok(meta) = fs::symlink_metadata(dst) {
            use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
            if !meta.is_file() || meta.nlink() != 1 {
                return Err("拒绝替换链接或非普通文件".into());
            }
            chown(&staged.0, Some(meta.uid()), Some(meta.gid()))
                .and_then(|_| file.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777)))
                .map_err(|_| "无法保留配置权限")?;
        }
        drop(file);
        staged.verify(bytes)?;
        Ok(staged)
    }

    fn verify(&self, bytes: &[u8]) -> Result<(), String> {
        if read_regular(&self.0)?.as_bytes() != bytes {
            return Err("暂存文件校验失败".into());
        }
        Ok(())
    }

    fn commit(mut self, path: &Path) -> Result<(), String> {
        fs::rename(&self.0, path).map_err(|_| "原子替换失败")?;
        self.0.clear();
        Ok(())
    }

    // The candidate has been renamed, but publication of the report failed.
    // Never discard the last good copy on an I/O error or a concurrent edit.
    fn restore(mut self, dst: &Path, candidate: &[u8]) -> Result<(), String> {
        let backup = std::mem::take(&mut self.0);
        if read_regular(dst).is_ok_and(|s| s.as_bytes() == candidate)
            && fs::rename(&backup, dst).is_ok()
        {
            Ok(())
        } else {
            Err(format!("未能还原运行文件，原配置保留在 {}", backup.display()))
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn verify_live(control: &impl Control, expected: &Snapshot) -> Result<(), String> {
    let current = control.snapshot()?;
    if !current.same_groups(expected) {
        return Err("自动组或其他策略成员回读不一致".into());
    }
    if current.selected != expected.selected {
        // A core without persisted selections may reset selectors on reload.
        // Never set a fallback group's "now": failover remains native.
        for (name, saved) in &expected.selected {
            if current.selected.get(name) != Some(saved) {
                if !current.reset(name) {
                    return Err("检测到新的手选结果，停止覆盖".into());
                }
                if control.select(name, saved) {
                    continue;
                }
                return Err("手选组无法恢复".into());
            }
        }
        if &control.snapshot()? != expected {
            return Err("手选结果回读不一致".into());
        }
    }
    Ok(())
}

fn recover(control: &impl Control, file: &Path, original: &str, before: &Snapshot) -> Result<(), String> {
    control.bound()?;
    if read_regular(file)? != original {
        return Err("运行文件已经变化，未覆盖其他配置".into());
    }
    // An absent reply is not proof that the core accepted the request.
    // If its current state is unknown, do not issue a blind second PUT.
    let actual = control.snapshot()?;
    let mut target = before.clone();
    target.preserve_choices(&actual);
    if actual == target {
        return control.check_network(original);
    }
    if !actual.same_groups(&target) {
        control.bound()?;
        if read_regular(file)? != original {
            return Err("原文件已改变，未覆盖其他配置".into());
        }
        if control.load(file)? != 204 {
            return Err("控制器拒绝恢复".into());
        }
        control.bound()?;
    }
    verify_live(control, &target)?;
    control.check_network(original)
}

struct Change<'a> {
    file: &'a Path,
    original: &'a str,
    before: &'a Snapshot,
    report: &'a Path,
    bytes: &'a [u8],
    plan: plan::Plan,
}

impl Change<'_> {
    fn check(&self, control: &impl Control) -> Result<(), String> {
        control.current()?;
        if read_regular(self.file)? != self.original {
            return Err("运行文件已改变，取消热重载".into());
        }
        Ok(())
    }

    fn apply(self, control: &impl Control, force: bool) -> Result<bool, String> {
        self.check(control)?;
        if !force && self.plan.expected == *self.before {
            atomic_write(self.report, self.bytes)?;
            return Ok(false);
        }
        if let Some(parent) = self.report.parent() {
            fs::create_dir_all(parent).map_err(|_| "无法准备报告目录")?;
        }
        let next = self.plan.yaml.as_bytes();
        let candidate = Stage::new(self.file, next)?;
        let backup = Stage::new(self.file, self.original.as_bytes())?;
        let pending = Stage::new(self.report, self.bytes)?;
        control.validate(&candidate.0)?;
        // A user or OpenClash itself might have switched profiles during -t.
        self.check(control)?;
        if control.snapshot()? != *self.before {
            return Err("校验期间策略或手选发生变化，保留原配置".into());
        }
        candidate.verify(next)?;
        control.check_network(self.original)?;
        self.check(control)?;
        let attempt = control.load(&candidate.0);
        if let Ok(status @ 400..=499) = attempt {
            return Err(format!("控制器拒绝热重载（HTTP {status}），原配置未改动"));
        }
        let commit = || -> Result<(), String> {
            if attempt? != 204 {
                return Err("热重载未返回 HTTP 204".into());
            }
            self.check(control)?;
            control.check_network(self.original)?;
            verify_live(control, &self.plan.expected)?;
            candidate.verify(next)?;
            pending.verify(self.bytes)?;
            backup.verify(self.original.as_bytes())?;
            self.check(control)?;
            candidate.commit(self.file)?;
            if let Err(e) = pending.commit(self.report) {
                backup.restore(self.file, next)?;
                return Err(e);
            }
            Ok(())
        };
        if let Err(error) = commit() {
            return match recover(control, self.file, self.original, self.before) {
                Ok(()) => Err(format!("{error}，已核实原配置，未重启")),
                Err(why) => Err(format!("{error}，恢复未确认（{why}），请核对运行状态，未重启")),
            };
        }
        Ok(true)
    }
}

pub(crate) fn requested(cfg: &AppConfig, no_reload: bool) -> bool {
    cfg.enabled && cfg.auto_reload && !no_reload
}

pub(crate) fn publish(
    paths: &Paths,
    cfg: &AppConfig,
    doc: &OrderDocument,
    active: Option<&Active<'_>>,
    force: bool,
) -> Result<Option<bool>, String> {
    let bytes = serde_json::to_vec(doc).map_err(|_| "序列化排序结果失败")?;
    if bytes.len() > MAX_ORDER_BYTES {
        return Err("排序报告超过 4 MiB，已保留原排序".into());
    }
    let report = paths.order_file(&doc.profile);
    let Some(control) = active else {
        atomic_write(&report, &bytes)?;
        return Ok(None);
    };
    if doc.profile != control.profile() {
        return Err("报告与活动订阅不匹配".into());
    }
    let raw = control.read_original()?;
    control.current()?;
    let before = control.snapshot()?;
    if before != control.start {
        return Err("巡检期间策略或手选发生改变，未加载本轮结果".into());
    }
    let plan = plan::build(&raw, &before, doc, cfg.region_strategy)?;
    let change = Change {
        file: control.runtime(), original: &raw, before: &before,
        report: &report, bytes: &bytes, plan,
    };
    change.apply(control, force).map(Some)
}
