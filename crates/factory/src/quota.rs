use crate::config::{Budget, Config};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::{timeout, Duration},
};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Window {
    pub label: String,
    pub remaining: u8,
    pub reset_at: Option<u64>,
    pub minutes: Option<u64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Quota {
    pub source: String,
    pub windows: Vec<Window>,
    pub observed_at: u64,
    pub credits_present: bool,
    pub blocked: bool,
    pub error: Option<String>,
}

/// A reset is only an estimate; a fresh snapshot must still authorize dispatch.
pub fn expected_reset(q: &Quota, b: &Budget, time: u64) -> Option<u64> {
    if q.error.is_some()
        || time.saturating_sub(q.observed_at) > b.max_snapshot_age_secs
        || (!b.allow_paid_overage && b.block_when_credits_present && q.credits_present)
    {
        return None;
    }
    let threshold = b
        .pause_percent
        .max(b.checkpoint_percent)
        .max(b.reserve_percent);
    let relevant: Vec<_> = q
        .windows
        .iter()
        .filter(|w| q.blocked || w.remaining <= threshold)
        .collect();
    if relevant.is_empty()
        || relevant
            .iter()
            .any(|w| w.reset_at.is_none_or(|t| t <= time))
    {
        return None;
    }
    relevant.iter().filter_map(|w| w.reset_at).max()
}

pub fn reset_below(q: &Quota, threshold: u8, time: u64) -> Option<u64> {
    if q.error.is_some() || q.blocked || q.source == "unknown" {
        return None;
    }
    let relevant: Vec<_> = q
        .windows
        .iter()
        .filter(|w| w.remaining <= threshold)
        .collect();
    if relevant.is_empty()
        || relevant
            .iter()
            .any(|w| w.reset_at.is_none_or(|t| t <= time))
    {
        return None;
    }
    relevant.iter().filter_map(|w| w.reset_at).max()
}
impl Quota {
    pub fn unknown(error: impl Into<String>) -> Self {
        Self {
            source: "unknown".into(),
            windows: vec![],
            observed_at: now(),
            credits_present: false,
            blocked: false,
            error: Some(error.into()),
        }
    }
    pub fn remaining(&self) -> Option<u8> {
        self.windows.iter().map(|w| w.remaining).min()
    }
    pub fn mock(config: &Config) -> Self {
        Self {
            source: "mock".into(),
            windows: vec![
                Window {
                    label: "5-hour allowance".into(),
                    remaining: config.mock.five_hour_remaining,
                    reset_at: Some(now() + 2 * 3600),
                    minutes: Some(300),
                },
                Window {
                    label: "Weekly allowance".into(),
                    remaining: config.mock.weekly_remaining,
                    reset_at: Some(now() + 3 * 86400),
                    minutes: Some(10080),
                },
            ],
            observed_at: now(),
            credits_present: false,
            blocked: false,
            error: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Decision {
    pub limit: usize,
    pub conservative: bool,
    pub priority_only: bool,
    pub reason: String,
}
pub fn decision(q: &Quota, b: &Budget, current_time: u64) -> Decision {
    let halted = |s: &str| Decision {
        limit: 0,
        conservative: true,
        priority_only: true,
        reason: s.into(),
    };
    if q.error.is_some() || current_time.saturating_sub(q.observed_at) > b.max_snapshot_age_secs {
        return halted("Unknown or stale quota; dispatch stopped");
    }
    if q.blocked {
        return halted("Provider reports a reached limit");
    }
    if !b.allow_paid_overage && b.block_when_credits_present && q.credits_present {
        return halted("Account reports spendable credits; paid overage guard");
    }
    let Some(percent) = q.remaining() else {
        return halted("No usable quota windows");
    };
    if percent <= b.pause_percent {
        return halted("Allowance exhausted or near exhaustion");
    }
    if percent <= b.checkpoint_percent.max(b.reserve_percent) {
        return halted("Checkpoint/reserve threshold; no new work");
    }
    if percent <= b.priority_only_percent {
        return Decision {
            limit: 1,
            conservative: true,
            priority_only: true,
            reason: "Priority-only mode".into(),
        };
    }
    if percent <= b.conservation_percent {
        return Decision {
            limit: b.max_concurrent_agents.min(2),
            conservative: true,
            priority_only: false,
            reason: "Conservation mode".into(),
        };
    }
    Decision {
        limit: b.max_concurrent_agents,
        conservative: false,
        priority_only: false,
        reason: "Normal operation".into(),
    }
}
pub fn parse_snapshot(result: &Value) -> Result<Quota> {
    let mut buckets = Vec::new();
    if let Some(all) = result
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    {
        for (name, b) in all {
            buckets.push((name.as_str(), b));
        }
    } else if let Some(b) = result.get("rateLimits").filter(|v| v.is_object()) {
        buckets.push(("codex", b));
    }
    let mut q = Quota {
        source: "codex-app-server".into(),
        windows: vec![],
        observed_at: now(),
        credits_present: false,
        blocked: result.get("ordinaryUsageAllowed").and_then(Value::as_bool) == Some(false),
        error: None,
    };
    for (bucket, data) in buckets {
        q.blocked |= data
            .get("rateLimitReachedType")
            .is_some_and(|v| !v.is_null());
        q.blocked |= data.get("spendControlReached").and_then(Value::as_bool) == Some(true);
        if let Some(left) = data
            .pointer("/individualLimit/remainingPercent")
            .and_then(Value::as_i64)
        {
            if data
                .pointer("/individualLimit/limit")
                .and_then(Value::as_str)
                != Some("unlimited")
            {
                q.windows.push(Window {
                    label: format!("{bucket}: individual limit"),
                    remaining: left.clamp(0, 100) as u8,
                    reset_at: data
                        .pointer("/individualLimit/resetsAt")
                        .and_then(Value::as_u64),
                    minutes: None,
                });
            }
        }
        q.credits_present |= data
            .pointer("/credits/hasCredits")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        q.credits_present |= data
            .pointer("/credits/unlimited")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        for key in ["primary", "secondary"] {
            let Some(w) = data.get(key).filter(|v| v.is_object()) else {
                continue;
            };
            let Some(used) = w.get("usedPercent").and_then(Value::as_i64) else {
                continue;
            };
            let minutes = w.get("windowDurationMins").and_then(Value::as_u64);
            let label = match minutes {
                Some(300) => "5-hour".into(),
                Some(10080) => "Weekly".into(),
                Some(m) => format!("{m} minute"),
                None => key.to_owned(),
            };
            q.windows.push(Window {
                label: format!("{bucket}: {label}"),
                remaining: (100 - used.clamp(0, 100)) as u8,
                reset_at: w.get("resetsAt").and_then(Value::as_u64),
                minutes,
            });
        }
    }
    if q.windows.is_empty() {
        bail!("Codex returned no usable quota windows");
    }
    Ok(q)
}
async fn read_response(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    id: i64,
) -> Result<Value> {
    while let Some(line) = lines.next_line().await? {
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("id").and_then(Value::as_i64) != Some(id) {
            continue;
        }
        if let Some(err) = value.get("error") {
            bail!("app-server RPC failed: {err}");
        }
        return value
            .get("result")
            .cloned()
            .ok_or_else(|| anyhow!("missing RPC result"));
    }
    bail!("app-server closed stdout")
}
pub async fn probe(binary: &str) -> Result<Quota> {
    // One bounded process per poll. Keep stdin open until RPC result; no inference turn is started.
    timeout(Duration::from_secs(15), async {
        let mut child=Command::new(binary).args(["app-server","--listen","stdio://"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()
            .context("cannot start Codex app-server")?;
        let mut stdin=child.stdin.take().context("missing app-server stdin")?;
        let mut lines=BufReader::new(child.stdout.take().context("missing app-server stdout")?).lines();
        let init=json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"software-factory","title":"Software Factory","version":"0.1.0"}}});
        stdin.write_all(format!("{init}\n").as_bytes()).await?;
        read_response(&mut lines,1).await?;
        stdin.write_all(b"{\"method\":\"initialized\"}\n").await?;
        stdin.write_all(b"{\"id\":2,\"method\":\"account/rateLimits/read\"}\n").await?;
        let result=read_response(&mut lines,2).await?;
        let _=child.kill().await;
        parse_snapshot(&result)
    }).await.context("quota probe timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn budget() -> Budget {
        Budget {
            monitor_interval_secs: 60,
            max_snapshot_age_secs: 180,
            max_concurrent_agents: 4,
            conservation_percent: 40,
            priority_only_percent: 20,
            checkpoint_percent: 10,
            pause_percent: 5,
            reserve_percent: 10,
            allow_paid_overage: false,
            block_when_credits_present: true,
        }
    }
    #[test]
    fn uses_most_restrictive_window() {
        let q=parse_snapshot(&json!({"rateLimits":{"primary":{"usedPercent":22,"windowDurationMins":300},"secondary":{"usedPercent":83,"windowDurationMins":10080}}})).unwrap();
        assert_eq!(q.remaining(), Some(17));
        assert!(decision(&q, &budget(), now()).priority_only);
    }
    #[test]
    fn reserve_and_staleness_stop_dispatch() {
        let q = parse_snapshot(&json!({"rateLimits":{"primary":{"usedPercent":91}}})).unwrap();
        assert_eq!(decision(&q, &budget(), now()).limit, 0);
        let mut q = parse_snapshot(&json!({"rateLimits":{"primary":{"usedPercent":10}}})).unwrap();
        q.observed_at = 0;
        assert_eq!(decision(&q, &budget(), 1000).limit, 0);
    }
    #[test]
    fn purchased_credits_fail_closed() {
        let q = parse_snapshot(
            &json!({"rateLimits":{"primary":{"usedPercent":10},"credits":{"hasCredits":true}}}),
        )
        .unwrap();
        assert_eq!(decision(&q, &budget(), now()).limit, 0);
    }
    #[test]
    fn reset_estimate_requires_all_restrictive_windows_and_fresh_telemetry() {
        let mut q = parse_snapshot(&json!({"rateLimits": {
            "primary": {"usedPercent": 92, "resetsAt": 1200},
            "secondary": {"usedPercent": 95, "resetsAt": 1800}
        }}))
        .unwrap();
        q.observed_at = 1000;
        assert_eq!(expected_reset(&q, &budget(), 1000), Some(1800));
        assert_eq!(expected_reset(&q, &budget(), 1181), None);
        assert_eq!(expected_reset(&q, &budget(), 1200), None);
        q.windows[0].reset_at = None;
        assert_eq!(expected_reset(&q, &budget(), 1000), None);
        assert_eq!(decision(&q, &budget(), 1000).limit, 0);
    }
}
