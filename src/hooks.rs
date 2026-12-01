use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::clean::{
    cleanup_scratch_12h, default_cache_dir, default_scratch_dir, enforce_proactive_anti_litter,
    AntiLitterRoots, ANTI_LITTER_RECENT_WINDOW_SECS,
};
use crate::config::{home_dir, OhMyAgyConfig};
use crate::eco::{
    scan_conversations, should_auto_compact, AUTO_COMPACT_COOLDOWN_SECS,
    PROACTIVE_SCAN_COOLDOWN_SECS, PROACTIVE_STOP_COOLDOWN_SECS,
};
use crate::json::{to_json_compact, JsonValue};
use crate::ledger::Ledger;
use crate::ls::collect_live_session_paths;
use crate::mission::Mission;
use crate::payload::{HookPayload, TranscriptStats};
use crate::statusline::{
    exhausted_buckets_for_model, format_tokens, format_usd, is_quota_exhausted,
    QUOTA_EXHAUSTED_WARNING, QUOTA_RECOVERY_THRESHOLD,
};
use crate::time_util::{is_stamp_elapsed, unix_secs_now, write_stamp_secs};

fn system_context_step(msg: &str) -> JsonValue {
    let mut inner = BTreeMap::new();
    inner.insert("systemMessage".into(), JsonValue::String(msg.to_string()));
    let mut step = BTreeMap::new();
    step.insert("systemMessage".into(), JsonValue::Object(inner));
    JsonValue::Object(step)
}

fn user_markdown_step(md: &str) -> JsonValue {
    let mut metadata = BTreeMap::new();
    metadata.insert("user_markdown".into(), JsonValue::String(md.to_string()));

    let mut inner = BTreeMap::new();
    // Empty systemMessage ensures the model receives zero extra tokens
    inner.insert("systemMessage".into(), JsonValue::String(String::new()));
    inner.insert("metadata".into(), JsonValue::Object(metadata));

    let mut step = BTreeMap::new();
    step.insert("systemMessage".into(), JsonValue::Object(inner));
    JsonValue::Object(step)
}

fn error_message_step(msg: &str) -> JsonValue {
    let mut inner = BTreeMap::new();
    inner.insert("userMessage".into(), JsonValue::String(msg.to_string()));
    let mut step = BTreeMap::new();
    step.insert("errorMessage".into(), JsonValue::Object(inner));
    JsonValue::Object(step)
}

struct BudgetCheck {
    stage: u8, // 0 = ok, 1 = warn, 2 = exceeded
    reasons: Vec<String>,
}

fn evaluate_budgets(
    session_usd: f64,
    ledger: &Ledger,
    cfg: &OhMyAgyConfig,
) -> BudgetCheck {
    let today_usd = ledger.summary_today().total_usd.max(session_usd);
    let week_usd = ledger.summary_last_days(7).total_usd.max(today_usd);
    let month_usd = ledger.summary_current_month().total_usd.max(today_usd);
    let warn_ratio = (cfg.budgets.warn_pct / 100.0).clamp(0.01, 1.0);

    let checks = [
        ("Phiên hiện tại", session_usd, cfg.budgets.session_usd),
        ("Hôm nay", today_usd, cfg.budgets.daily_usd),
        ("7 ngày qua", week_usd, cfg.budgets.weekly_usd),
        ("Tháng này", month_usd, cfg.budgets.monthly_usd),
    ];

    let mut stage = 0u8;
    let mut reasons = Vec::new();
    for (label, spent, limit_opt) in checks {
        if let Some(limit) = limit_opt {
            if limit > 0.0 {
                let ratio = spent / limit;
                if ratio >= 1.0 {
                    stage = stage.max(2);
                    reasons.push(format!(
                        "**{}**: {} / {} ({:.0}%)",
                        label,
                        format_usd(spent),
                        format_usd(limit),
                        ratio * 100.0
                    ));
                } else if ratio >= warn_ratio {
                    stage = stage.max(1);
                    reasons.push(format!(
                        "**{}**: {} / {} ({:.0}%)",
                        label,
                        format_usd(spent),
                        format_usd(limit),
                        ratio * 100.0
                    ));
                }
            }
        }
    }
    BudgetCheck { stage, reasons }
}

fn spawn_detached_agy_compact() -> bool {
    let mut cmd = Command::new("agy");
    cmd.args(["conversations", "compact", "--yes"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.spawn() {
        Ok(_child) => true,
        #[cfg(windows)]
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            Command::new("cmd")
                .args(["/C", "agy", "conversations", "compact", "--yes"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .is_ok()
        }
        Err(_) => false,
    }
}

pub fn maybe_auto_compact_conversations<F>(
    cli_dir: &Path,
    cache_dir: &Path,
    now_secs: i64,
    spawner: F,
) -> bool
where
    F: FnOnce() -> bool,
{
    let stamp = cache_dir.join("auto-compact.stamp");
    if !is_stamp_elapsed(&stamp, now_secs, AUTO_COMPACT_COOLDOWN_SECS) {
        return false;
    }
    let stats = scan_conversations(cli_dir, now_secs);
    if !should_auto_compact(&stats) {
        return false;
    }
    let _ = write_stamp_secs(&stamp, now_secs);
    spawner()
}

pub fn handle_hook(
    event_override: Option<&str>,
    payload: &HookPayload,
    data_dir: &Path,
    cfg: &OhMyAgyConfig,
) -> String {
    let scratch_dir = default_scratch_dir();
    let litter_roots = AntiLitterRoots::default();
    let cache_dir = default_cache_dir();
    let cli_dir = home_dir().join(".gemini").join("antigravity-cli");
    handle_hook_with_full_env(
        event_override,
        payload,
        data_dir,
        cfg,
        Some(&scratch_dir),
        Some((&litter_roots, &cache_dir)),
        Some(&cache_dir),
        Some(&cli_dir),
        spawn_detached_agy_compact,
    )
}

#[cfg(test)]
pub fn handle_hook_with_scratch(
    event_override: Option<&str>,
    payload: &HookPayload,
    data_dir: &Path,
    cfg: &OhMyAgyConfig,
    scratch_dir: Option<&Path>,
) -> String {
    handle_hook_with_env(event_override, payload, data_dir, cfg, scratch_dir, None)
}

#[cfg(test)]
pub fn handle_hook_with_env(
    event_override: Option<&str>,
    payload: &HookPayload,
    data_dir: &Path,
    cfg: &OhMyAgyConfig,
    scratch_dir: Option<&Path>,
    anti_litter: Option<(&AntiLitterRoots, &Path)>,
) -> String {
    let cache = anti_litter.map(|(_, c)| c);
    handle_hook_with_full_env(
        event_override,
        payload,
        data_dir,
        cfg,
        scratch_dir,
        anti_litter,
        cache,
        None,
        || false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn handle_hook_with_full_env<F>(
    event_override: Option<&str>,
    payload: &HookPayload,
    data_dir: &Path,
    cfg: &OhMyAgyConfig,
    scratch_dir: Option<&Path>,
    anti_litter: Option<(&AntiLitterRoots, &Path)>,
    cache_dir: Option<&Path>,
    auto_compact_cli_dir: Option<&Path>,
    compact_spawner: F,
) -> String
where
    F: FnOnce() -> bool,
{
    let event = event_override
        .filter(|s| !s.is_empty())
        .unwrap_or(&payload.hook_event_name);

    let stats = if !payload.transcript_path.is_empty() {
        TranscriptStats::scan_file(Path::new(&payload.transcript_path)).ok()
    } else {
        None
    };

    let mut ledger = Ledger::load(data_dir);
    let mut dirty = ledger.record_hook(payload, stats.as_ref());

    let session_usd = ledger
        .sessions
        .get(&payload.conversation_id)
        .map(|s| s.total_usd)
        .unwrap_or_else(|| stats.as_ref().map(|x| x.estimated_usd).unwrap_or(0.0));

    let response = match event {
        "PreToolUse" => {
            let mut m = BTreeMap::new();
            m.insert("decision".into(), JsonValue::String("allow".into()));
            JsonValue::Object(m)
        }
        "Stop" => {
            if let Some(sdir) = scratch_dir {
                cleanup_scratch_12h(sdir);
            }
            let now_secs = unix_secs_now();
            if let Some((roots, cache)) = anti_litter {
                let stop_stamp = cache.join("proactive-stop.stamp");
                if is_stamp_elapsed(&stop_stamp, now_secs, PROACTIVE_STOP_COOLDOWN_SECS) {
                    let _ = write_stamp_secs(&stop_stamp, now_secs);
                    let live_paths = collect_live_session_paths(false);
                    let _ = enforce_proactive_anti_litter(
                        roots,
                        cache,
                        &live_paths,
                        ANTI_LITTER_RECENT_WINDOW_SECS,
                    );
                }
            }
            if let (Some(cache), Some(cli_dir)) = (cache_dir, auto_compact_cli_dir) {
                let _ = maybe_auto_compact_conversations(cli_dir, cache, now_secs, compact_spawner);
            }
            let check = evaluate_budgets(session_usd, &ledger, cfg);
            let hard_stopped = cfg.budgets.hard_stop && check.stage >= 2;
            let normal_stop = payload.termination_reason.is_empty()
                || payload.termination_reason == "NO_TOOL_CALL";

            let mut m = BTreeMap::new();
            let mut continued = false;
            if normal_stop && payload.fully_idle && !hard_stopped && !payload.cwd.is_empty() {
                if let Some((mpath, mut mission)) = Mission::find_for_cwd(Path::new(&payload.cwd)) {
                    if mission.is_active() {
                        if mission.loops_used < mission.max_loops {
                            mission.loops_used += 1;
                            mission.updated_ts = unix_secs_now();
                            let _ = mission.save_to(&mpath);
                            let reason = mission.render_anchor();
                            m.insert("decision".into(), JsonValue::String("continue".into()));
                            m.insert("reason".into(), JsonValue::String(reason));
                            continued = true;
                        } else {
                            mission.status = "paused".to_string();
                            mission.updated_ts = unix_secs_now();
                            let _ = mission.save_to(&mpath);
                        }
                    }
                }
            }
            if !continued {
                // `Stop` requires `"decision"` (any string != "continue" allows stopping)
                m.insert("decision".into(), JsonValue::String("stop".into()));
            }
            JsonValue::Object(m)
        }
        "SessionStart" => {
            let check = evaluate_budgets(session_usd, &ledger, cfg);
            let today_usd = ledger.summary_today().total_usd;
            if cfg.hooks.show_session_welcome || (cfg.hooks.inline_budget_alerts && check.stage >= 1)
            {
                let msg = if check.stage >= 1 {
                    format!(
                        "> ⚠️ **oh-my-agy Budget Notice**: {} — dùng `/cost-hud` hoặc `oh-my-agy report` để xem chi tiết.",
                        check.reasons.join(" · ")
                    )
                } else {
                    let lim_txt = cfg
                        .budgets
                        .daily_usd
                        .map(|l| format!(" / {}", format_usd(l)))
                        .unwrap_or_default();
                    format!(
                        "> 💰 **oh-my-agy**: Chi tiêu hôm nay **{}{}** · Theme `{}` · `/cost-hud` để xem báo cáo.",
                        format_usd(today_usd),
                        lim_txt,
                        cfg.theme.as_str()
                    )
                };
                let mut m = BTreeMap::new();
                m.insert(
                    "injectSteps".into(),
                    JsonValue::Array(vec![user_markdown_step(&msg)]),
                );
                JsonValue::Object(m)
            } else {
                JsonValue::Object(BTreeMap::new())
            }
        }
        "PreInvocation" => {
            let check = evaluate_budgets(session_usd, &ledger, cfg);
            if cfg.budgets.hard_stop && check.stage >= 2 {
                let msg = format!(
                    "⛔ oh-my-agy đã chặn lượt gọi model vì chạm giới hạn ngân sách: {}. Điều chỉnh bằng `oh-my-agy budget --hard-stop off`.",
                    check.reasons.join(" | ")
                );
                let mut m = BTreeMap::new();
                m.insert(
                    "injectSteps".into(),
                    JsonValue::Array(vec![error_message_step(&msg)]),
                );
                m.insert(
                    "terminationBehavior".into(),
                    JsonValue::String("terminate".into()),
                );
                JsonValue::Object(m)
            } else if !payload.cwd.is_empty()
                && (payload.invocation_num <= 1 || payload.invocation_num % 6 == 0)
            {
                if let Some((_, mission)) = Mission::find_for_cwd(Path::new(&payload.cwd)) {
                    if mission.is_active() {
                        let mut m = BTreeMap::new();
                        m.insert(
                            "injectSteps".into(),
                            JsonValue::Array(vec![system_context_step(&mission.render_anchor())]),
                        );
                        return to_json_compact(&JsonValue::Object(m));
                    }
                }
                JsonValue::Object(BTreeMap::new())
            } else {
                JsonValue::Object(BTreeMap::new())
            }
        }
        "PostInvocation" => {
            let mut steps = Vec::new();
            let check = evaluate_budgets(session_usd, &ledger, cfg);
            let prev_stage = ledger
                .sessions
                .get(&payload.conversation_id)
                .map(|s| s.alert_stage)
                .unwrap_or(0);

            if cfg.hooks.inline_budget_alerts && check.stage > prev_stage {
                if let Some(s) = ledger.sessions.get_mut(&payload.conversation_id) {
                    s.alert_stage = check.stage;
                    dirty = true;
                }
                let icon = if check.stage >= 2 { "🚨" } else { "⚠️" };
                let heading = if check.stage >= 2 {
                    "Budget Exceeded"
                } else {
                    "Budget Warning"
                };
                let md = format!(
                    "> {} **oh-my-agy {}**: {} · Xem chi tiết bằng `/cost-hud` hoặc `oh-my-agy report`.",
                    icon,
                    heading,
                    check.reasons.join(" · ")
                );
                steps.push(user_markdown_step(&md));
            }

            let effective_model = if !payload.model_name.trim().is_empty() {
                payload.model_name.clone()
            } else {
                ledger
                    .sessions
                    .get(&payload.conversation_id)
                    .map(|s| s.model.clone())
                    .unwrap_or_default()
            };
            let exhausted = exhausted_buckets_for_model(&ledger.quotas, &effective_model);
            let prev_quota_alerted = ledger
                .sessions
                .get(&payload.conversation_id)
                .map(|s| s.quota_alerted)
                .unwrap_or(false);

            if cfg.hooks.inline_budget_alerts && !exhausted.is_empty() && !prev_quota_alerted {
                if let Some(s) = ledger.sessions.get_mut(&payload.conversation_id) {
                    s.quota_alerted = true;
                    dirty = true;
                }
                let bucket_labels: Vec<String> = exhausted
                    .iter()
                    .map(|q| {
                        let lbl = if q.is_5h() {
                            "5h"
                        } else if q.is_weekly() {
                            "wk"
                        } else {
                            q.id.as_str()
                        };
                        format!(
                            "{}:{:.1}%",
                            lbl,
                            (q.remaining_fraction * 100.0).clamp(0.0, 100.0)
                        )
                    })
                    .collect();
                let md = format!(
                    "> ⚠️ **oh-my-agy Quota Exhausted ({})**: {} · Chạy `oh-my-agy usage` để xem reset.",
                    bucket_labels.join(", "),
                    QUOTA_EXHAUSTED_WARNING
                );
                steps.push(user_markdown_step(&md));
            } else if exhausted.is_empty() && prev_quota_alerted {
                let any_near_empty = ledger
                    .quotas
                    .iter()
                    .filter(|q| !q.disabled && (q.is_5h() || q.is_weekly()))
                    .any(|q| is_quota_exhausted(q) || q.remaining_fraction <= QUOTA_RECOVERY_THRESHOLD);
                if !any_near_empty {
                    if let Some(s) = ledger.sessions.get_mut(&payload.conversation_id) {
                        s.quota_alerted = false;
                        dirty = true;
                    }
                }
            }

            if cfg.hooks.show_turn_footer {
                let today_usd = ledger.summary_today().total_usd.max(session_usd);
                let tok_part = if let Some(st) = &stats {
                    format!(
                        " · Tokens: {}↑ / {}⚡cache / {}↓",
                        format_tokens(st.input_tokens),
                        format_tokens(st.cache_read_tokens),
                        format_tokens(st.output_tokens)
                    )
                } else {
                    String::new()
                };
                let md = format!(
                    "<sub>💰 Session **{}** · Today **{}**{}</sub>",
                    format_usd(session_usd),
                    format_usd(today_usd),
                    tok_part
                );
                steps.push(user_markdown_step(&md));
            }

            if let Some((roots, cache)) = anti_litter {
                let scan_stamp = cache.join("proactive-scan.stamp");
                let now_secs = unix_secs_now();
                if is_stamp_elapsed(&scan_stamp, now_secs, PROACTIVE_SCAN_COOLDOWN_SECS) {
                    let _ = write_stamp_secs(&scan_stamp, now_secs);
                    let live_paths = collect_live_session_paths(false);
                    let rep = enforce_proactive_anti_litter(
                        roots,
                        cache,
                        &live_paths,
                        ANTI_LITTER_RECENT_WINDOW_SECS,
                    );
                    if !rep.quarantined.is_empty() {
                        let msg = format!(
                            "[Zero-Litter Guard] Quarantined {} newly dropped probe item(s) ({}) to trash (undo: `oh-my-agy clean undo {}`). Always write temporary scripts/logs/diffs inside `$TEMP/oh-my-agy-scratch/<session-id>/`, NEVER in `C:\\`, `~`, or `Projects`.",
                            rep.quarantined.len(),
                            rep.quarantined.join(", "),
                            rep.token
                        );
                        steps.push(system_context_step(&msg));
                    }
                }
            }

            let mut m = BTreeMap::new();
            if !steps.is_empty() {
                m.insert("injectSteps".into(), JsonValue::Array(steps));
            }
            JsonValue::Object(m)
        }
        _ => JsonValue::Object(BTreeMap::new()),
    };

    if dirty {
        let _ = ledger.save(data_dir);
    }

    to_json_compact(&response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;
    use crate::payload::StatusPayload;
    use crate::time_util::unix_nanos_now;

    #[test]
    fn stop_hook_returns_required_decision_and_budget_alert_fires_once() {
        let tmp = std::env::temp_dir().join(format!("oh-my-agy-hook-test-{}", unix_nanos_now()));
        let _ = std::fs::create_dir_all(&tmp);

        let mut cfg = OhMyAgyConfig::default();
        cfg.budgets.session_usd = Some(0.50);
        cfg.budgets.warn_pct = 80.0;

        let mut ledger = Ledger::default();
        ledger.record_status(&StatusPayload {
            conversation_id: "conv-alert".into(),
            total_usd: 0.45, // 90% of $0.50 -> stage 1
            has_cost: true,
            ..Default::default()
        });
        ledger.save(&tmp).unwrap();

        let hook_payload = HookPayload {
            conversation_id: "conv-alert".into(),
            hook_event_name: "PostInvocation".into(),
            ..Default::default()
        };

        // First PostInvocation triggers inline user_markdown alert with empty systemMessage
        let out1 = handle_hook_with_scratch(Some("PostInvocation"), &hook_payload, &tmp, &cfg, None);
        let v1 = parse_json(&out1).unwrap();
        let step0 = &v1.get("injectSteps").unwrap().as_arr().unwrap()[0];
        assert_eq!(
            step0
                .get_path(&["systemMessage", "systemMessage"])
                .and_then(|x| x.as_str()),
            Some("")
        );
        assert!(step0
            .get_path(&["systemMessage", "metadata", "user_markdown"])
            .and_then(|x| x.as_str())
            .unwrap()
            .contains("Budget Warning"));

        // Second PostInvocation at same stage must NOT spam
        let out2 = handle_hook_with_scratch(Some("PostInvocation"), &hook_payload, &tmp, &cfg, None);
        assert_eq!(out2, "{}");

        // Stop hook must return required decision != continue when no mission is active
        let stop_out = handle_hook_with_scratch(Some("Stop"), &hook_payload, &tmp, &cfg, None);
        let vstop = parse_json(&stop_out).unwrap();
        assert_eq!(vstop.get_str("decision"), Some("stop"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stop_hook_continues_active_mission_and_respects_cancel_and_max_loops() {
        let tmp = std::env::temp_dir().join(format!("oh-my-agy-ralph-{}", unix_nanos_now()));
        let ws = tmp.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let mpath = Mission::file_path_for_start(&ws);
        let m = Mission {
            goal: "Complete full migration".into(),
            verify_cmd: Some("cargo test".into()),
            max_loops: 2,
            ..Default::default()
        };
        m.save_to(&mpath).unwrap();

        let cfg = OhMyAgyConfig::default();
        let mut p = HookPayload {
            conversation_id: "conv-m".into(),
            cwd: ws.display().to_string(),
            hook_event_name: "Stop".into(),
            termination_reason: "NO_TOOL_CALL".into(),
            fully_idle: true,
            ..Default::default()
        };

        // Loop 1 -> continue
        let r1 = parse_json(&handle_hook_with_scratch(Some("Stop"), &p, &tmp, &cfg, None)).unwrap();
        assert_eq!(r1.get_str("decision"), Some("continue"));
        assert!(r1.get_str("reason").unwrap().contains("Loop 1/2"));

        // USER_CANCELED must always stop immediately
        p.termination_reason = "USER_CANCELED".into();
        let rc = parse_json(&handle_hook_with_scratch(Some("Stop"), &p, &tmp, &cfg, None)).unwrap();
        assert_eq!(rc.get_str("decision"), Some("stop"));

        // Loop 2 -> continue
        p.termination_reason = "NO_TOOL_CALL".into();
        let r2 = parse_json(&handle_hook_with_scratch(Some("Stop"), &p, &tmp, &cfg, None)).unwrap();
        assert_eq!(r2.get_str("decision"), Some("continue"));

        // Loop 3 exceeds max_loops=2 -> stops and pauses mission
        let r3 = parse_json(&handle_hook_with_scratch(Some("Stop"), &p, &tmp, &cfg, None)).unwrap();
        assert_eq!(r3.get_str("decision"), Some("stop"));
        let (_, final_m) = Mission::find_for_cwd(&ws).unwrap();
        assert_eq!(final_m.status, "paused");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stop_hook_prunes_12h_scratch_subdirs_and_spares_fresh_or_outside() {
        use std::fs::{self, OpenOptions};
        use std::time::{Duration, SystemTime};

        let tmp = std::env::temp_dir().join(format!("oh-my-agy-stop-scratch-{}", unix_nanos_now()));
        let scratch = tmp.join("oh-my-agy-scratch");
        let outside = tmp.join("outside-precious");
        let old_sub = scratch.join("sess-old-13h");
        let fresh_sub = scratch.join("sess-fresh-2h");
        let locked_old_sub = scratch.join("sess-locked-15h");
        fs::create_dir_all(&old_sub).unwrap();
        fs::create_dir_all(&fresh_sub).unwrap();
        fs::create_dir_all(&locked_old_sub).unwrap();
        fs::create_dir_all(&outside).unwrap();

        fs::write(old_sub.join("probe.log"), "old").unwrap();
        fs::write(fresh_sub.join("active.log"), "fresh").unwrap();
        let locked_file = locked_old_sub.join("busy.log");
        fs::write(&locked_file, "busy").unwrap();
        fs::write(outside.join("keep.txt"), "precious").unwrap();

        let old_time = SystemTime::now() - Duration::from_secs(14 * 3600);
        let backdate = |p: &Path, is_dir: bool| {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                let mut oo = OpenOptions::new();
                oo.write(true);
                if is_dir {
                    oo.custom_flags(0x0200_0000);
                }
                if let Ok(f) = oo.open(p) {
                    let _ = f.set_modified(old_time);
                }
            }
            #[cfg(not(windows))]
            {
                let _ = is_dir;
                if let Ok(f) = OpenOptions::new().read(true).open(p) {
                    let _ = f.set_modified(old_time);
                }
            }
        };

        backdate(&old_sub.join("probe.log"), false);
        backdate(&old_sub, true);
        backdate(&locked_file, false);
        backdate(&locked_old_sub, true);
        backdate(&outside.join("keep.txt"), false);
        backdate(&outside, true);

        let _lock = OpenOptions::new().read(true).write(true).open(&locked_file).unwrap();

        let cfg = OhMyAgyConfig::default();
        let p = HookPayload {
            conversation_id: "conv-scratch".into(),
            hook_event_name: "Stop".into(),
            ..Default::default()
        };
        let out = parse_json(&handle_hook_with_scratch(
            Some("Stop"),
            &p,
            &tmp,
            &cfg,
            Some(&scratch),
        ))
        .unwrap();
        assert_eq!(out.get_str("decision"), Some("stop"));

        assert!(!old_sub.exists(), ">12h scratch subdir must be removed on Stop");
        assert!(fresh_sub.exists(), "<12h scratch subdir must be preserved");
        #[cfg(windows)]
        assert!(locked_old_sub.exists(), "locked >12h scratch subdir must be preserved");
        assert!(outside.join("keep.txt").is_file(), "outside dir must NEVER be touched");

        drop(_lock);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn post_invocation_and_stop_proactive_anti_litter_quarantines_probes_only() {
        use std::fs;

        let tmp = std::env::temp_dir().join(format!("oh-my-agy-antilitter-hook-{}", unix_nanos_now()));
        let root_c = tmp.join("c_root");
        let home = tmp.join("home");
        let projects = tmp.join("projects");
        let cache = tmp.join("cache");
        for d in [&root_c, &home, &projects, &cache] {
            fs::create_dir_all(d).unwrap();
        }

        // Newly dropped probes in c_root & home
        let probe_c = root_c.join("tmp-hook-probe.cjs");
        fs::write(&probe_c, "console.log('litter');").unwrap();
        let probe_home = home.join("ego_t99.mjs");
        fs::write(&probe_home, "export {};").unwrap();

        // Protected BAN & git repos must stay untouched
        let dll = root_c.join("vfcompat.dll");
        fs::write(&dll, "MZ").unwrap();
        let kilop = projects.join("kilop");
        fs::create_dir_all(kilop.join(".git")).unwrap();

        let roots = AntiLitterRoots {
            drive_root: Some(root_c.clone()),
            home: Some(home.clone()),
            projects: Some(projects.clone()),
        };
        let cfg = OhMyAgyConfig::default();
        let p = HookPayload {
            conversation_id: "conv-antilitter".into(),
            hook_event_name: "PostInvocation".into(),
            ..Default::default()
        };

        let out = parse_json(&handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        let steps = out.get("injectSteps").unwrap().as_arr().unwrap();
        let msg = steps[0]
            .get_path(&["systemMessage", "systemMessage"])
            .and_then(|x| x.as_str())
            .unwrap();
        assert!(msg.contains("Zero-Litter Guard"));
        assert!(!probe_c.exists());
        assert!(!probe_home.exists());
        assert!(dll.exists());
        assert!(kilop.exists());

        // Drop another probe and trigger Stop hook -> also quarantined
        let probe_stop = root_c.join("nope");
        fs::create_dir_all(&probe_stop).unwrap();
        let stop_out = parse_json(&handle_hook_with_env(
            Some("Stop"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        assert_eq!(stop_out.get_str("decision"), Some("stop"));
        assert!(!probe_stop.exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn post_invocation_and_stop_respect_proactive_scan_stamp_cooldowns() {
        use std::fs;

        let tmp = std::env::temp_dir().join(format!("oh-my-agy-hook-cooldown-{}", unix_nanos_now()));
        let root_c = tmp.join("c_root");
        let home = tmp.join("home");
        let projects = tmp.join("projects");
        let cache = tmp.join("cache");
        for d in [&root_c, &home, &projects, &cache] {
            fs::create_dir_all(d).unwrap();
        }

        let roots = AntiLitterRoots {
            drive_root: Some(root_c.clone()),
            home: Some(home.clone()),
            projects: Some(projects.clone()),
        };
        let cfg = OhMyAgyConfig::default();
        let p = HookPayload {
            conversation_id: "conv-cooldown".into(),
            hook_event_name: "PostInvocation".into(),
            ..Default::default()
        };

        // 1. Fresh scan stamp within < 600s -> PostInvocation skips scan entirely (probe NOT touched)
        let now = unix_secs_now();
        write_stamp_secs(&cache.join("proactive-scan.stamp"), now - 120).unwrap();
        let probe_post = root_c.join("tmp-skip-me.cjs");
        fs::write(&probe_post, "console.log(1);").unwrap();

        let out_skip = handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        );
        assert_eq!(out_skip, "{}");
        assert!(probe_post.exists(), "probe must stay untouched while <600s cooldown is active");

        // 2. Expired proactive-scan.stamp (>= 600s) -> PostInvocation scans & quarantines probe + updates stamp
        write_stamp_secs(&cache.join("proactive-scan.stamp"), now - 650).unwrap();
        let out_scan = parse_json(&handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        assert!(out_scan.get("injectSteps").is_some());
        assert!(!probe_post.exists(), "probe must be quarantined after >=600s cooldown expiry");

        // 3. Stop stamp within < 60s -> Stop skips anti-litter scan
        write_stamp_secs(&cache.join("proactive-stop.stamp"), now - 20).unwrap();
        let probe_stop_skip = root_c.join("nope");
        fs::create_dir_all(&probe_stop_skip).unwrap();
        let _ = handle_hook_with_env(
            Some("Stop"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        );
        assert!(probe_stop_skip.exists(), "Stop must skip proactive scan while <60s cooldown active");

        // 4. Stop stamp >= 60s -> Stop scans & quarantines probe
        write_stamp_secs(&cache.join("proactive-stop.stamp"), now - 75).unwrap();
        let _ = handle_hook_with_env(
            Some("Stop"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        );
        assert!(!probe_stop_skip.exists(), "Stop must scan after >=60s cooldown expiry");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stop_hook_auto_compact_gates_on_count_cooldown_and_precompact_guard() {
        use std::cell::Cell;
        use std::fs;

        let tmp = std::env::temp_dir().join(format!("oh-my-agy-autocompact-{}", unix_nanos_now()));
        let cli_dir = tmp.join("cli");
        let conv_dir = cli_dir.join("conversations");
        let pre_dir = cli_dir.join("conversations_precompact");
        let cache = tmp.join("cache");
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&pre_dir).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let now = unix_secs_now();
        let spawn_count = Cell::new(0usize);

        // 1. Under threshold (10 DBs) -> never spawns
        for i in 0..10 {
            fs::write(conv_dir.join(format!("{}.db", i)), b"db").unwrap();
        }
        assert!(!maybe_auto_compact_conversations(&cli_dir, &cache, now, || {
            spawn_count.set(spawn_count.get() + 1);
            true
        }));
        assert_eq!(spawn_count.get(), 0);
        assert!(!cache.join("auto-compact.stamp").exists());

        // 2. Over threshold (301 DBs), no stamp, no precompact bloat -> triggers & writes stamp
        for i in 10..301 {
            fs::write(conv_dir.join(format!("{}.db", i)), b"dbdata1234").unwrap();
        }
        assert!(maybe_auto_compact_conversations(&cli_dir, &cache, now, || {
            spawn_count.set(spawn_count.get() + 1);
            true
        }));
        assert_eq!(spawn_count.get(), 1);
        assert!(cache.join("auto-compact.stamp").is_file());

        // 3. Within 6h cooldown (now + 3600) -> does NOT trigger again
        assert!(!maybe_auto_compact_conversations(&cli_dir, &cache, now + 3600, || {
            spawn_count.set(spawn_count.get() + 1);
            true
        }));
        assert_eq!(spawn_count.get(), 1);

        // 4. After 6h cooldown (now + 21601), but precompact already >= half of db_bytes -> skipped!
        fs::write(pre_dir.join("backup.db"), vec![b'x'; 2000]).unwrap();
        assert!(!maybe_auto_compact_conversations(&cli_dir, &cache, now + 21_601, || {
            spawn_count.set(spawn_count.get() + 1);
            true
        }));
        assert_eq!(spawn_count.get(), 1);

        // 5. After removing heavy precompact, Stop hook integration triggers spawner
        let _ = fs::remove_file(pre_dir.join("backup.db"));
        let cfg = OhMyAgyConfig::default();
        let p = HookPayload {
            conversation_id: "conv-ac".into(),
            hook_event_name: "Stop".into(),
            ..Default::default()
        };
        // Backdate stamp > 6h ago relative to real wall clock
        write_stamp_secs(&cache.join("auto-compact.stamp"), unix_secs_now() - 22_000).unwrap();
        let out = parse_json(&handle_hook_with_full_env(
            Some("Stop"),
            &p,
            &tmp,
            &cfg,
            None,
            None,
            Some(&cache),
            Some(&cli_dir),
            || {
                spawn_count.set(spawn_count.get() + 1);
                true
            },
        ))
        .unwrap();
        assert_eq!(out.get_str("decision"), Some("stop"));
        assert_eq!(spawn_count.get(), 2);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn post_invocation_warns_once_on_quota_exhaustion_and_stays_clean_above_10pct() {
        use crate::payload::QuotaBucket;

        let tmp = std::env::temp_dir().join(format!("oh-my-agy-quota-hook-{}", unix_nanos_now()));
        let cache = tmp.join("cache");
        let roots = AntiLitterRoots {
            drive_root: Some(tmp.join("c_root")),
            home: Some(tmp.join("home")),
            projects: Some(tmp.join("projects")),
        };
        std::fs::create_dir_all(&cache).unwrap();

        let cfg = OhMyAgyConfig::default();
        // Keep proactive-scan cooldown active (<600s) so warm PostInvocation touches zero roots
        write_stamp_secs(&cache.join("proactive-scan.stamp"), unix_secs_now() - 60).unwrap();

        // 1. Healthy quotas (>= 10%) -> zero warnings, returns "{}"
        let mut ledger = Ledger::default();
        ledger.update_quotas(vec![
            QuotaBucket {
                id: "gemini-5h".into(),
                group: "Gemini Models".into(),
                window: "5h".into(),
                remaining_fraction: 0.45,
                reset_in_seconds: Some(3600),
                reset_time: None,
                disabled: false,
            },
            QuotaBucket {
                id: "3p-5h".into(),
                group: "Claude and GPT models".into(),
                window: "5h".into(),
                remaining_fraction: 0.12,
                reset_in_seconds: Some(3600),
                reset_time: None,
                disabled: false,
            },
        ]);
        ledger.save(&tmp).unwrap();

        let p = HookPayload {
            conversation_id: "conv-q".into(),
            model_name: "Claude Opus 4.6".into(),
            hook_event_name: "PostInvocation".into(),
            ..Default::default()
        };
        let clean_out = handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        );
        assert_eq!(clean_out, "{}");

        // 2. Active pool (3p-5h) drops to <= 1% -> emits fallback warning once
        ledger.quotas[1].remaining_fraction = 0.005;
        ledger.save(&tmp).unwrap();

        let warn_out = parse_json(&handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        let md = warn_out.get("injectSteps").unwrap().as_arr().unwrap()[0]
            .get_path(&["systemMessage", "metadata", "user_markdown"])
            .and_then(|x| x.as_str())
            .unwrap();
        assert!(md.contains(QUOTA_EXHAUSTED_WARNING));
        assert!(md.contains("5h:0.5%"));

        // 3. Repeated PostInvocation while still exhausted must NOT spam
        let repeat_out = handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        );
        assert_eq!(repeat_out, "{}");

        // 4. Quota resets (>= 10%) and later hits 0% again -> resets flag and alerts on next drop
        let mut l2 = Ledger::load(&tmp);
        l2.quotas[1].remaining_fraction = 0.90;
        l2.save(&tmp).unwrap();
        assert_eq!(
            handle_hook_with_env(
                Some("PostInvocation"),
                &p,
                &tmp,
                &cfg,
                None,
                Some((&roots, &cache)),
            ),
            "{}"
        );

        let mut l3 = Ledger::load(&tmp);
        l3.quotas[1].remaining_fraction = 0.0;
        l3.save(&tmp).unwrap();
        let rewarn = parse_json(&handle_hook_with_env(
            Some("PostInvocation"),
            &p,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        let md2 = rewarn.get("injectSteps").unwrap().as_arr().unwrap()[0]
            .get_path(&["systemMessage", "metadata", "user_markdown"])
            .and_then(|x| x.as_str())
            .unwrap();
        assert!(md2.contains(QUOTA_EXHAUSTED_WARNING));

        // 5. HookPayload carrying inline "quota" JSON also updates ledger and triggers warning
        let inline_payload = HookPayload::from_json(
            &parse_json(
                r#"{
                    "conversationId": "conv-inline-q",
                    "modelName": "Gemini 4 Neon",
                    "hookEventName": "PostInvocation",
                    "quota": {
                        "gemini-5h": { "remaining_fraction": 0.01, "reset_in_seconds": 1800 }
                    }
                }"#,
            )
            .unwrap(),
        );
        let inline_out = parse_json(&handle_hook_with_env(
            Some("PostInvocation"),
            &inline_payload,
            &tmp,
            &cfg,
            None,
            Some((&roots, &cache)),
        ))
        .unwrap();
        let md3 = inline_out.get("injectSteps").unwrap().as_arr().unwrap()[0]
            .get_path(&["systemMessage", "metadata", "user_markdown"])
            .and_then(|x| x.as_str())
            .unwrap();
        assert!(md3.contains(QUOTA_EXHAUSTED_WARNING));
        assert!(md3.contains("5h:1.0%"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
