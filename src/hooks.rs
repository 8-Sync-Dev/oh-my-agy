use std::collections::BTreeMap;
use std::path::Path;

use crate::config::OhMyAgyConfig;
use crate::json::{to_json_compact, JsonValue};
use crate::ledger::Ledger;
use crate::payload::{HookPayload, TranscriptStats};
use crate::statusline::{format_tokens, format_usd};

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

pub fn handle_hook(
    event_override: Option<&str>,
    payload: &HookPayload,
    data_dir: &Path,
    cfg: &OhMyAgyConfig,
) -> String {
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
            // `Stop` requires `"decision"` (any string != "continue" allows stopping)
            let mut m = BTreeMap::new();
            m.insert("decision".into(), JsonValue::String("stop".into()));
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
        let out1 = handle_hook(Some("PostInvocation"), &hook_payload, &tmp, &cfg);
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
        let out2 = handle_hook(Some("PostInvocation"), &hook_payload, &tmp, &cfg);
        assert_eq!(out2, "{}");

        // Stop hook must return required decision != continue
        let stop_out = handle_hook(Some("Stop"), &hook_payload, &tmp, &cfg);
        let vstop = parse_json(&stop_out).unwrap();
        assert_eq!(vstop.get_str("decision"), Some("stop"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
