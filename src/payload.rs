use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::json::{parse_json, JsonValue};
use crate::time_util::{countdown_secs_from_rfc3339, unix_secs_now};

#[derive(Debug, Clone)]
pub struct QuotaBucket {
    pub id: String,
    pub group: String,
    pub window: String,
    pub remaining_fraction: f64,
    pub reset_in_seconds: Option<u64>,
    pub reset_time: Option<String>,
    pub disabled: bool,
}

impl QuotaBucket {
    pub fn effective_reset_secs(&self, now_secs: i64) -> Option<u64> {
        if let Some(rt) = &self.reset_time {
            if let Some(secs) = countdown_secs_from_rfc3339(rt, now_secs) {
                return Some(secs);
            }
        }
        self.reset_in_seconds.filter(|&s| s > 0)
    }

    pub fn is_5h(&self) -> bool {
        let w = self.window.to_lowercase();
        let id = self.id.to_lowercase();
        w == "5h" || id.contains("5h") || id.contains("five")
    }

    pub fn is_weekly(&self) -> bool {
        let w = self.window.to_lowercase();
        let id = self.id.to_lowercase();
        w.contains("week") || w == "wk" || id.contains("week") || id.contains("wk")
    }

    pub fn is_3p(&self) -> bool {
        let id = self.id.to_lowercase();
        let g = self.group.to_lowercase();
        id.starts_with("3p") || g.contains("claude") || g.contains("gpt")
    }
}

pub fn infer_group_and_window(id: &str) -> (String, String) {
    let lower = id.to_lowercase();
    let group = if lower.starts_with("3p") || lower.contains("claude") || lower.contains("gpt") {
        "Claude and GPT models".to_string()
    } else {
        "Gemini Models".to_string()
    };
    let window = if lower.contains("5h") || lower.contains("five") {
        "5h".to_string()
    } else if lower.contains("week") || lower.contains("wk") {
        "weekly".to_string()
    } else {
        id.to_string()
    };
    (group, window)
}

fn quota_sort_key(q: &QuotaBucket) -> (u8, u8, String) {
    let group_rank = if q.is_3p() { 1 } else { 0 };
    let win_rank = if q.is_5h() {
        0
    } else if q.is_weekly() {
        1
    } else {
        2
    };
    (group_rank, win_rank, q.id.clone())
}

pub fn sort_quotas(quotas: &mut [QuotaBucket]) {
    quotas.sort_by_key(quota_sort_key);
}

#[derive(Debug, Clone, Default)]
pub struct StatusPayload {
    pub conversation_id: String,
    pub conversation_title: String,
    pub cwd: String,
    pub model_name: String,
    pub effort: String,
    pub agent_state: String,
    pub plan_tier: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub context_window_size: u64,
    pub used_percentage: f64,
    pub quotas: Vec<QuotaBucket>,
    pub total_usd: f64,
    pub subagent_usd: f64,
    pub has_cost: bool,
    pub cost_estimated: bool,
}

pub fn parse_quota_object(v: &JsonValue) -> Vec<QuotaBucket> {
    let mut quotas = Vec::new();
    let now = unix_secs_now();
    if let Some(qobj) = v.get("quota").and_then(|q| q.as_obj()) {
        for (id, val) in qobj {
            if let Some(rem) = val.get_f64("remaining_fraction") {
                let (inferred_group, inferred_window) = infer_group_and_window(id);
                let group = val
                    .get_str("group")
                    .map(|s| s.to_string())
                    .unwrap_or(inferred_group);
                let window = val
                    .get_str("window")
                    .map(|s| s.to_string())
                    .unwrap_or(inferred_window);
                let reset_time = val.get_str("reset_time").map(|s| s.to_string());
                let reset_in_seconds = val.get_u64("reset_in_seconds").or_else(|| {
                    reset_time
                        .as_deref()
                        .and_then(|rt| countdown_secs_from_rfc3339(rt, now))
                });
                quotas.push(QuotaBucket {
                    id: id.clone(),
                    group,
                    window,
                    remaining_fraction: rem.clamp(0.0, 1.0),
                    reset_in_seconds,
                    reset_time,
                    disabled: val.get_bool("disabled").unwrap_or(false),
                });
            }
        }
        sort_quotas(&mut quotas);
    }
    quotas
}

impl StatusPayload {
    pub fn from_json(v: &JsonValue) -> Self {
        let mut p = Self::default();
        p.conversation_id = v
            .get_str("conversation_id")
            .or_else(|| v.get_str("session_id"))
            .unwrap_or("")
            .to_string();
        p.conversation_title = v.get_str("conversation_title").unwrap_or("").to_string();
        p.cwd = v
            .get_str("cwd")
            .or_else(|| v.get_path(&["workspace", "current_dir"]).and_then(|x| x.as_str()))
            .unwrap_or("")
            .to_string();

        if let Some(m) = v.get("model") {
            if let Some(s) = m.as_str() {
                p.model_name = s.to_string();
            } else {
                p.model_name = m
                    .get_str("display_name")
                    .or_else(|| m.get_str("id"))
                    .unwrap_or("")
                    .to_string();
                p.effort = m.get_str("effort").unwrap_or("").to_string();
            }
        }

        p.agent_state = v
            .get_str("agent_state")
            .unwrap_or("idle")
            .trim()
            .to_lowercase();
        if p.agent_state.is_empty() {
            p.agent_state = "idle".to_string();
        }
        p.plan_tier = v.get_str("plan_tier").unwrap_or("").to_string();

        if let Some(cw) = v.get("context_window") {
            p.input_tokens = cw.get_u64("total_input_tokens").unwrap_or(0);
            p.output_tokens = cw.get_u64("total_output_tokens").unwrap_or(0);
            p.cache_read_tokens = cw
                .get_path(&["current_usage", "cache_read_input_tokens"])
                .and_then(|x| x.as_u64())
                .or_else(|| cw.get_u64("cache_read_tokens"))
                .unwrap_or(0);
            p.context_window_size = cw.get_u64("context_window_size").unwrap_or(0);
            p.used_percentage = cw.get_f64("used_percentage").unwrap_or_else(|| {
                if p.context_window_size > 0 {
                    ((p.input_tokens + p.output_tokens) as f64 / p.context_window_size as f64)
                        * 100.0
                } else {
                    0.0
                }
            });
        }

        p.quotas = parse_quota_object(v);

        if let Some(c) = v.get("cost") {
            if let Some(total) = c.get_f64("total_usd") {
                p.total_usd = total.max(0.0);
                p.has_cost = true;
            }
            if let Some(sub) = c.get_f64("subagent_usd") {
                p.subagent_usd = sub.max(0.0);
            }
            p.cost_estimated = c.get_bool("estimated").unwrap_or(false);
        }

        p
    }

    pub fn project_name(&self) -> String {
        project_basename(&self.cwd)
    }
}

/// Parses JSON output from `agy -p "/usage" --output-format json`.
pub fn parse_agy_usage_output(raw: &str) -> Result<Vec<QuotaBucket>, String> {
    let val = parse_json(raw)?;
    let groups = val
        .get_path(&["command", "data", "groups"])
        .and_then(|x| x.as_arr())
        .ok_or_else(|| "missing command.data.groups in /usage JSON".to_string())?;
    let now = unix_secs_now();
    let mut out = Vec::new();
    for grp in groups {
        let gname = grp.get_str("name").unwrap_or("Models").to_string();
        if let Some(buckets) = grp.get("buckets").and_then(|x| x.as_arr()) {
            for b in buckets {
                let id = b.get_str("id").unwrap_or("").to_string();
                let (_, inferred_win) = infer_group_and_window(&id);
                let window = b
                    .get_str("window")
                    .map(|s| s.to_string())
                    .unwrap_or(inferred_win);
                let rem = b.get_f64("remaining_fraction").unwrap_or(0.0).clamp(0.0, 1.0);
                let reset_time = b.get_str("reset_time").map(|s| s.to_string());
                let reset_in_seconds = b.get_u64("reset_in_seconds").or_else(|| {
                    reset_time
                        .as_deref()
                        .and_then(|rt| countdown_secs_from_rfc3339(rt, now))
                });
                let disabled = b.get_bool("disabled").unwrap_or(false);
                out.push(QuotaBucket {
                    id,
                    group: gname.clone(),
                    window,
                    remaining_fraction: rem,
                    reset_in_seconds,
                    reset_time,
                    disabled,
                });
            }
        }
    }
    sort_quotas(&mut out);
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct HookPayload {
    pub conversation_id: String,
    pub cwd: String,
    pub transcript_path: String,
    pub model_name: String,
    pub hook_event_name: String,
    pub invocation_num: u64,
    pub termination_reason: String,
    pub fully_idle: bool,
    #[allow(dead_code)]
    pub continuation_active: bool,
    pub quotas: Vec<QuotaBucket>,
}

impl Default for HookPayload {
    fn default() -> Self {
        Self {
            conversation_id: String::new(),
            cwd: String::new(),
            transcript_path: String::new(),
            model_name: String::new(),
            hook_event_name: String::new(),
            invocation_num: 0,
            termination_reason: String::new(),
            fully_idle: true,
            continuation_active: false,
            quotas: Vec::new(),
        }
    }
}

impl HookPayload {
    pub fn from_json(v: &JsonValue) -> Self {
        let cwd = v
            .get_str("cwd")
            .or_else(|| {
                v.get("workspacePaths")
                    .and_then(|a| a.as_arr())
                    .and_then(|a| a.first())
                    .and_then(|x| x.as_str())
            })
            .unwrap_or("")
            .to_string();

        Self {
            conversation_id: v
                .get_str("conversationId")
                .or_else(|| v.get_str("conversation_id"))
                .unwrap_or("")
                .to_string(),
            cwd,
            transcript_path: v
                .get_str("transcriptPath")
                .or_else(|| v.get_str("transcript_path"))
                .unwrap_or("")
                .to_string(),
            model_name: v
                .get_str("modelName")
                .or_else(|| v.get_str("model_name"))
                .unwrap_or("")
                .to_string(),
            hook_event_name: v
                .get_str("hookEventName")
                .or_else(|| v.get_str("hook_event_name"))
                .unwrap_or("")
                .to_string(),
            invocation_num: v.get_u64("invocationNum").unwrap_or(0),
            termination_reason: v
                .get_str("terminationReason")
                .or_else(|| v.get_str("termination_reason"))
                .unwrap_or("")
                .to_string(),
            fully_idle: v
                .get_bool("fullyIdle")
                .or_else(|| v.get_bool("fully_idle"))
                .unwrap_or(true),
            continuation_active: v
                .get_bool("continuationActive")
                .or_else(|| v.get_bool("continuation_active"))
                .unwrap_or(false),
            quotas: parse_quota_object(v),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModelUsage {
    pub turns: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct TranscriptStats {
    pub turns: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
    pub last_model: String,
    pub per_model: BTreeMap<String, ModelUsage>,
}

/// Fallback per-1M token list-price rates (input_usd, cache_read_usd, output_usd).
/// Used only when authoritative `cost.total_usd` from `agy` statusLine is unavailable.
pub fn model_rates_per_million(model: &str) -> (f64, f64, f64) {
    let m = model.to_lowercase();
    if m.contains("flash-lite") || m.contains("flash_lite") || m.contains("lite") {
        (0.10, 0.01, 0.40)
    } else if m.contains("flash") {
        (0.30, 0.03, 2.50)
    } else if m.contains("opus") {
        (15.0, 1.50, 75.0)
    } else if m.contains("sonnet") {
        (3.0, 0.30, 15.0)
    } else if m.contains("haiku") {
        (0.80, 0.08, 4.0)
    } else {
        (1.25, 0.125, 10.0)
    }
}

pub fn estimate_cost_usd(
    model: &str,
    input_tokens: u64,
    cache_read_tokens: u64,
    output_tokens: u64,
) -> f64 {
    let (in_rate, cache_rate, out_rate) = model_rates_per_million(model);
    (input_tokens as f64 * in_rate
        + cache_read_tokens as f64 * cache_rate
        + output_tokens as f64 * out_rate)
        / 1_000_000.0
}

impl TranscriptStats {
    pub fn scan_file(path: &Path) -> Result<Self, String> {
        let file = File::open(path)
            .map_err(|e| format!("failed to open transcript {}: {}", path.display(), e))?;
        let reader = BufReader::new(file);
        let mut stats = Self::default();

        for line_res in reader.lines() {
            let Ok(line) = line_res else {
                continue;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            if !trimmed.contains("input_tokens") && !trimmed.contains("output_tokens") {
                continue;
            }
            let Ok(val) = parse_json(trimmed) else {
                continue;
            };
            let in_tok = val.get_u64("input_tokens").unwrap_or(0);
            let cache_tok = val.get_u64("cache_read_tokens").unwrap_or(0);
            let out_tok = val.get_u64("output_tokens").unwrap_or(0);
            if in_tok == 0 && cache_tok == 0 && out_tok == 0 {
                continue;
            }
            let model = val.get_str("model").unwrap_or("unknown").to_string();
            let usd = estimate_cost_usd(&model, in_tok, cache_tok, out_tok);

            stats.turns += 1;
            stats.input_tokens += in_tok;
            stats.cache_read_tokens += cache_tok;
            stats.output_tokens += out_tok;
            stats.estimated_usd += usd;
            stats.last_model = model.clone();

            let entry = stats.per_model.entry(model).or_default();
            entry.turns += 1;
            entry.input_tokens += in_tok;
            entry.cache_read_tokens += cache_tok;
            entry.output_tokens += out_tok;
            entry.estimated_usd += usd;
        }

        Ok(stats)
    }
}

pub fn project_basename(cwd: &str) -> String {
    if cwd.is_empty() {
        return "workspace".to_string();
    }
    Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace")
        .to_string()
}

/// Fast pure-Rust `.git/HEAD` walker (handles both normal repos and git worktrees).
pub fn read_git_branch(cwd: &Path) -> Option<String> {
    let mut dir: Option<&Path> = Some(cwd);
    while let Some(cur) = dir {
        let dot_git = cur.join(".git");
        if dot_git.is_dir() {
            return parse_head_file(&dot_git.join("HEAD"));
        } else if dot_git.is_file() {
            if let Ok(content) = fs::read_to_string(&dot_git) {
                if let Some(rest) = content.trim().strip_prefix("gitdir:") {
                    let gd = rest.trim();
                    let gitdir = if Path::new(gd).is_absolute() {
                        PathBuf::from(gd)
                    } else {
                        cur.join(gd)
                    };
                    return parse_head_file(&gitdir.join("HEAD"));
                }
            }
        }
        dir = cur.parent();
    }
    None
}

fn parse_head_file(head_path: &Path) -> Option<String> {
    let content = fs::read_to_string(head_path).ok()?;
    let trimmed = content.trim();
    if let Some(r) = trimmed.strip_prefix("ref:") {
        let r = r.trim();
        let branch = r.strip_prefix("refs/heads/").unwrap_or(r);
        if !branch.is_empty() {
            return Some(branch.to_string());
        }
    } else if trimmed.len() >= 7 {
        return Some(trimmed[..7].to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_payload_full_schema() {
        let raw = r#"{
            "cwd": "/home/alexng/tools/oh-my-agy",
            "conversation_id": "conv-123",
            "conversation_title": "Real-time cost HUD",
            "model": { "id": "Gemini 4 Carbon (Medium)", "effort": "medium" },
            "context_window": {
                "total_input_tokens": 88244,
                "total_output_tokens": 61074,
                "context_window_size": 1048576,
                "used_percentage": 14.24
            },
            "quota": {
                "gemini-weekly": { "remaining_fraction": 0.9378, "reset_in_seconds": 560580 },
                "gemini-5h": { "remaining_fraction": 0.65, "reset_in_seconds": 7200 }
            },
            "agent_state": "WORKING",
            "plan_tier": "Pro",
            "cost": { "total_usd": 0.4213, "subagent_usd": 0.05, "estimated": false }
        }"#;
        let v = parse_json(raw).unwrap();
        let p = StatusPayload::from_json(&v);
        assert_eq!(p.conversation_id, "conv-123");
        assert_eq!(p.project_name(), "oh-my-agy");
        assert_eq!(p.agent_state, "working");
        assert_eq!(p.quotas.len(), 2);
        assert_eq!(p.quotas[0].id, "gemini-5h");
        assert_eq!(p.quotas[1].id, "gemini-weekly");
        assert!((p.total_usd - 0.4213).abs() < 1e-9);
        assert!((p.subagent_usd - 0.05).abs() < 1e-9);
        assert!(p.has_cost);
    }

    #[test]
    fn parses_agy_usage_command_json() {
        let raw = r#"{
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.9968, "reset_time": "2026-12-07T04:34:30Z"},
                                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.9874, "reset_time": "2026-11-30T09:34:30Z"}
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z"},
                                {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z"}
                            ]
                        }
                    ]
                }
            }
        }"#;
        let quotas = parse_agy_usage_output(raw).unwrap();
        assert_eq!(quotas.len(), 4);
        assert_eq!(quotas[0].id, "gemini-5h");
        assert_eq!(quotas[1].id, "gemini-weekly");
        assert_eq!(quotas[2].id, "3p-5h");
        assert_eq!(quotas[3].id, "3p-weekly");
        assert_eq!(quotas[2].reset_in_seconds, None);
    }
}
