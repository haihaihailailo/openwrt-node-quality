//! Each profile owns its history inside the atomically replaced order document.
//! Keep only timestamps, a test-target discriminator and delay. A zero is an
//! observed failure. A missing sample never implies failure.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub const GEN204_URL: &str = "https://www.gstatic.com/generate_204";
pub const OPENAI_URL: &str = "https://auth.openai.com/favicon.ico";
const WINDOW: usize = 16;
const TTL: u64 = 14 * 86_400;
const DUPLICATE_SECS: u64 = 10;
const MIN_SAMPLES: usize = 3;
const FULL_CONFIDENCE: f64 = 8.0;

// Seconds since epoch, endpoint tag, delay in ms.
#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Sample(u64, u32, u32);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    regular: Vec<Sample>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ai: Vec<Sample>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Stability {
    pub samples: usize,
    pub success_pct: f64,
    pub jitter_ms: Option<f64>,
    pub penalty: f64,
}

fn target_tag(url: &str) -> u32 {
    let bytes = Sha256::digest(url.as_bytes());
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

// Coalesce a whole batch, including the stored tail. Replacing just the
// first match can leave two copies of the same retry after a replay.
fn compact(series: &mut Vec<Sample>, now: u64) {
    series.retain(|&Sample(t, _, ms)| t > 0 && t <= now && now - t <= TTL && ms <= 60_000);
    series.sort_by_key(|s| (s.1, s.0));
    series.dedup_by(|newer, older| {
        if newer.1 == older.1 && newer.0 - older.0 <= DUPLICATE_SECS {
            *older = *newer;
            true
        } else {
            false
        }
    });
    series.sort_unstable_by_key(|s| (s.0, s.1));
    series.drain(..series.len().saturating_sub(WINDOW));
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn stats(series: &[Sample]) -> Option<Stability> {
    if series.is_empty() {
        return None;
    }
    let mut successes = 0;
    let mut pairs = 0;
    let (mut changes, mut baseline) = (0.0, 0.0);
    for (i, &Sample(_, target, ms)) in series.iter().enumerate() {
        if ms == 0 {
            continue;
        }
        successes += 1;
        // Never compare different endpoints or bridge a failed attempt.
        if let Some(&Sample(_, _, prev)) = series[..i].iter().rev().find(|s| s.1 == target) {
            if prev > 0 {
                pairs += 1;
                changes += f64::from(prev.abs_diff(ms));
                baseline += (f64::from(prev) + f64::from(ms)) / 2.0;
            }
        }
    }
    let samples = series.len();
    let success = f64::from(successes) / samples as f64;
    let jitter = (pairs >= 2).then(|| changes / f64::from(pairs));
    // Absolute floor avoids overreacting to a few ms on a fast link. A slow
    // but steady long-haul link is not penalized for its higher baseline.
    let jitter_ratio = jitter.map_or(0.0, |j| {
        ((j - 5.0).max(0.0) / (baseline / f64::from(pairs)).max(100.0)).min(1.0)
    });
    let confidence = if samples < MIN_SAMPLES {
        0.0
    } else {
        (samples as f64 / FULL_CONFIDENCE).min(1.0)
    };
    Some(Stability {
        samples,
        success_pct: round1(100.0 * success),
        jitter_ms: jitter.map(round1),
        penalty: round1(confidence * (35.0 * (1.0 - success) + 15.0 * jitter_ratio)),
    })
}

impl History {
    pub fn is_empty(&self) -> bool {
        self.regular.is_empty() && self.ai.is_empty()
    }

    pub fn regular(&self) -> Option<Stability> {
        stats(&self.regular)
    }

    pub fn ai(&self) -> Option<Stability> {
        stats(&self.ai)
    }

    pub fn update(
        previous: Option<&Self>,
        proxy: Option<&Value>,
        started: u64,
        now: u64,
        delay: Option<u32>,
        ai_delay: Option<u32>,
    ) -> Self {
        let mut result = previous.cloned().unwrap_or_default();
        compact(&mut result.regular, now);
        compact(&mut result.ai, now);
        if let Some(extra) = proxy.and_then(|p| p.get("extra")).and_then(Value::as_object) {
            for (url, info) in extra {
                let series = if url == OPENAI_URL {
                    &mut result.ai
                } else if (url.starts_with("https://") || url.starts_with("http://"))
                    && url.ends_with("/generate_204") && !url.contains(['?', '#', '@'])
                {
                    &mut result.regular
                } else {
                    continue;
                };
                let Some(rows) = info.get("history").and_then(Value::as_array) else {
                    continue;
                };
                let tag = target_tag(url);
                for row in rows.iter().rev().take(WINDOW).rev() {
                    let Some(ms) = row.get("delay").and_then(Value::as_u64)
                        .and_then(|d| u32::try_from(d).ok()) else { continue };
                    let Some(t) = row.get("time").and_then(Value::as_str)
                        .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
                        .and_then(|ts| u64::try_from(ts.unix_timestamp()).ok()) else { continue };
                    series.push(Sample(t, tag, ms));
                }
                // Bound scratch space to one target's window plus the saved window.
                compact(series, now);
            }
        }
        for (series, url, measured) in [
            (&mut result.regular, GEN204_URL, delay),
            (&mut result.ai, OPENAI_URL, ai_delay),
        ] {
            if let Some(ms) = measured {
                let tag = target_tag(url);
                if !series.iter().any(|s| s.1 == tag && s.0 >= started) {
                    series.push(Sample(started, tag, ms));
                    compact(series, now);
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timeout_counts_but_missing_expired_and_sparse_history_are_neutral() {
        let a = History::update(None, None, 100, 100, Some(0), None);
        let b = History::update(Some(&a), None, 200, 200, Some(100), None);
        assert_eq!(b.regular().unwrap().penalty, 0.0);
        assert_eq!(b.regular().unwrap().success_pct, 50.0);
        let c = History::update(Some(&b), None, 300, 300, None, Some(300));
        assert_eq!(c.regular().unwrap().samples, 2);
        assert_eq!(c.ai().unwrap().success_pct, 100.0);
        let d = History::update(Some(&c), None, 400, 400, Some(105), None);
        assert_eq!(d.regular().unwrap().success_pct, 66.7);
        assert!(d.regular().unwrap().penalty > 0.0);
        let e = History::update(Some(&d), None, 500 + TTL, 500 + TTL, None, None);
        assert!(e.is_empty());
    }

    #[test]
    fn deduplicate_and_never_mix_test_destinations_or_lanes() {
        let row = |minute,delay| json!({"time":format!("1970-01-01T00:0{minute}:00.123Z"), "delay":delay});
        let proxy = json!({"extra":{
            (GEN204_URL):{"history":[row(1,60),row(3,61),row(5,60),row(6,65000),row(7,0),{"time":"bad","delay":0}]},
            "https://example.org/generate_204":{"history":[row(2,600),row(4,601),row(6,600)]},
            "https://private.test/generate_204?private=1":{"history":[row(1,0)]},
            (OPENAI_URL):{"history":[row(2,0),row(4,200),row(6,0)]}
        }});
        let a = History::update(None, Some(&proxy), 299, 360, Some(60), None);
        let b = History::update(Some(&a), Some(&proxy), 299, 360, Some(60), None);
        assert_eq!(b.regular().unwrap().samples, 6);
        assert_eq!(b.regular().unwrap().jitter_ms, Some(1.0));
        assert_eq!(b.regular().unwrap().penalty, 0.0);
        assert_eq!(b.ai().unwrap().success_pct, 33.3);
        assert!(b.ai().unwrap().jitter_ms.is_none());
        assert!(b.ai().unwrap().penalty > 0.0);
        let raw = serde_json::to_string(&b).unwrap();
        assert!(!raw.contains("http"));
        assert_eq!(serde_json::to_string(&a).unwrap(), raw);
    }

    #[test]
    fn bounded_window_recovers_and_jitter_respects_the_link_baseline() {
        let mut h = History::default();
        for t in 1..=8 {
            h = History::update(Some(&h), None, t*100, t*100, Some(60 + (t % 2) as u32 * 140),
                Some(600 + (t % 2) as u32 * 140));
        }
        assert_eq!(h.regular().unwrap().jitter_ms, Some(140.0));
        assert_eq!(h.regular().unwrap().penalty, 15.0);
        assert!(h.ai().unwrap().penalty < 5.0);
        for t in 9..=40 {
            h = History::update(Some(&h), None, t*100, t*100, Some(65), Some(520));
        }
        assert_eq!(h.regular().unwrap().samples, WINDOW);
        assert_eq!(h.ai().unwrap().samples, WINDOW);
        assert_eq!(h.regular().unwrap().penalty, 0.0);
        assert_eq!(h.ai().unwrap().penalty, 0.0);
    }

    #[test]
    fn regression_dense_retries_replay_without_duplicating_the_last_failure() {
        let rows = json!([
            {"time":"1970-01-01T00:00:20Z","delay":45},
            {"time":"1970-01-01T00:00:40Z","delay":48},
            {"time":"1970-01-01T00:01:00Z","delay":20},
            {"time":"1970-01-01T00:01:08Z","delay":30},
            {"time":"1970-01-01T00:01:16Z","delay":0}
        ]);
        let proxy = json!({"extra":{
            (GEN204_URL):{"history":rows},
            (OPENAI_URL):{"history":rows}
        }});
        let mut h = History::default();
        for t in 100..104 {
            h = History::update(Some(&h), Some(&proxy), t, t, None, None);
            for s in [h.regular().unwrap(), h.ai().unwrap()] {
                assert_eq!(s.samples, 3);
                assert_eq!(s.success_pct, 66.7);
                assert_eq!(s.penalty, 4.4);
            }
        }
    }
}
