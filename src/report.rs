use std::collections::BTreeMap;

use crate::config::OhMyAgyConfig;
use crate::json::{to_json_pretty, JsonValue};
use crate::ledger::Ledger;
use crate::payload::{QuotaBucket, TranscriptStats};
use crate::statusline::{
    color_for_ratio, format_tokens, format_usd, is_quota_exhausted, progress_bar,
    QUOTA_EXHAUSTED_WARNING,
};
use crate::time_util::{format_countdown, last_n_days_ymds, unix_secs_now};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Terminal,
    Markdown,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportPeriod {
    Today,
    Week,
    Month,
    All,
}

impl ReportPeriod {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "today" | "day" => Some(ReportPeriod::Today),
            "week" | "7d" => Some(ReportPeriod::Week),
            "month" | "30d" => Some(ReportPeriod::Month),
            "all" => Some(ReportPeriod::All),
            _ => None,
        }
    }
}

pub fn render_report(
    ledger: &Ledger,
    cfg: &OhMyAgyConfig,
    period: ReportPeriod,
    format: ReportFormat,
) -> String {
    let today = ledger.summary_today();
    let week = ledger.summary_last_days(7);
    let month = ledger.summary_current_month();
    let all = ledger.summary_all();

    if format == ReportFormat::Json {
        let mut root = BTreeMap::new();
        let mk = |s: &crate::ledger::PeriodSummary| {
            let mut m = BTreeMap::new();
            m.insert("total_usd".into(), JsonValue::Number(s.total_usd));
            m.insert("subagent_usd".into(), JsonValue::Number(s.subagent_usd));
            m.insert("input_tokens".into(), JsonValue::Number(s.input_tokens as f64));
            m.insert("output_tokens".into(), JsonValue::Number(s.output_tokens as f64));
            m.insert(
                "cache_read_tokens".into(),
                JsonValue::Number(s.cache_read_tokens as f64),
            );
            m.insert("sessions".into(), JsonValue::Number(s.session_count as f64));
            JsonValue::Object(m)
        };
        root.insert("today".into(), mk(&today));
        root.insert("last_7_days".into(), mk(&week));
        root.insert("this_month".into(), mk(&month));
        root.insert("all_time".into(), mk(&all));
        return to_json_pretty(&JsonValue::Object(root));
    }

    let days_count = match period {
        ReportPeriod::Today => 1,
        ReportPeriod::Week => 7,
        ReportPeriod::Month | ReportPeriod::All => 14,
    };
    let day_keys = last_n_days_ymds(days_count);
    let max_day_usd = day_keys
        .iter()
        .filter_map(|k| ledger.daily.get(k).map(|d| d.total_usd))
        .fold(0.0f64, f64::max)
        .max(0.01);

    // Aggregate per-project totals
    let mut by_project: BTreeMap<String, (f64, u64, usize)> = BTreeMap::new();
    for s in ledger.sessions.values() {
        let proj = if s.project.is_empty() {
            "workspace".to_string()
        } else {
            s.project.clone()
        };
        let e = by_project.entry(proj).or_insert((0.0, 0, 0));
        e.0 += s.total_usd;
        e.1 += s.input_tokens + s.output_tokens;
        e.2 += 1;
    }
    let mut projects_vec: Vec<(String, f64, u64, usize)> = by_project
        .into_iter()
        .map(|(k, (u, t, c))| (k, u, t, c))
        .collect();
    projects_vec.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    // Recent/top sessions
    let mut sessions_vec: Vec<_> = ledger.sessions.values().collect();
    sessions_vec.sort_by(|a, b| b.updated_ts.cmp(&a.updated_ts));

    let cache_denom = (all.input_tokens + all.cache_read_tokens).max(1);
    let cache_pct = (all.cache_read_tokens as f64 / cache_denom as f64) * 100.0;

    if format == ReportFormat::Markdown {
        let mut out = String::new();
        out.push_str("## 💰 oh-my-agy Usage & Cost Report\n\n");
        out.push_str("| Period | Total USD | Subagent USD | Input | Cache Read | Output | Sessions |\n");
        out.push_str("| :--- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for (lbl, s) in [
            ("Today", &today),
            ("Last 7 Days", &week),
            ("This Month", &month),
            ("All Time", &all),
        ] {
            out.push_str(&format!(
                "| **{}** | {} | {} | {} | {} | {} | {} |\n",
                lbl,
                format_usd(s.total_usd),
                format_usd(s.subagent_usd),
                format_tokens(s.input_tokens),
                format_tokens(s.cache_read_tokens),
                format_tokens(s.output_tokens),
                s.session_count
            ));
        }

        out.push_str(&format!("\n- **Cache Hit Ratio (All Time)**: `{:.1}%`\n", cache_pct));
        if let Some(lim) = cfg.budgets.daily_usd {
            let pct = (today.total_usd / lim) * 100.0;
            out.push_str(&format!(
                "- **Daily Budget**: `{} / {}` ({:.1}%)\n",
                format_usd(today.total_usd),
                format_usd(lim),
                pct
            ));
        }
        if let Some(lim) = cfg.budgets.monthly_usd {
            let pct = (month.total_usd / lim) * 100.0;
            out.push_str(&format!(
                "- **Monthly Budget**: `{} / {}` ({:.1}%)\n",
                format_usd(month.total_usd),
                format_usd(lim),
                pct
            ));
        }

        if !projects_vec.is_empty() {
            out.push_str("\n### 📁 Top Projects\n\n");
            out.push_str("| Project | Total USD | Tokens | Sessions |\n| :--- | ---: | ---: | ---: |\n");
            for (proj, usd, toks, cnt) in projects_vec.iter().take(8) {
                out.push_str(&format!(
                    "| `{}` | {} | {} | {} |\n",
                    proj,
                    format_usd(*usd),
                    format_tokens(*toks),
                    cnt
                ));
            }
        }

        if !ledger.quotas.is_empty() {
            out.push('\n');
            out.push_str(&render_usage_quotas(
                &ledger.quotas,
                ledger.quotas_updated_ts,
                ReportFormat::Markdown,
            ));
        }

        if !sessions_vec.is_empty() {
            out.push_str("\n### 💬 Recent Sessions\n\n");
            out.push_str("| Date | Project | Model | Cost USD | Tokens | Title |\n| :--- | :--- | :--- | ---: | ---: | :--- |\n");
            for s in sessions_vec.iter().take(8) {
                let title = if s.title.is_empty() {
                    &s.conversation_id
                } else {
                    &s.title
                };
                out.push_str(&format!(
                    "| {} | `{}` | {} | {} | {} | {} |\n",
                    s.last_ymd,
                    s.project,
                    s.model,
                    format_usd(s.total_usd),
                    format_tokens(s.input_tokens + s.output_tokens),
                    title.replace('|', "/")
                ));
            }
        }
        return out;
    }

    // Rich Terminal ANSI Output
    let mut out = String::new();
    out.push_str("\x1b[1;38;5;81m╔══════════════════════════════════════════════════════════════╗\x1b[0m\n");
    out.push_str("\x1b[1;38;5;81m║            💰 oh-my-agy Usage & Cost Dashboard              ║\x1b[0m\n");
    out.push_str("\x1b[1;38;5;81m╚══════════════════════════════════════════════════════════════╝\x1b[0m\n\n");

    for (lbl, s, budget) in [
        ("Today     ", &today, cfg.budgets.daily_usd),
        ("Last 7d   ", &week, cfg.budgets.weekly_usd),
        ("This Month", &month, cfg.budgets.monthly_usd),
        ("All Time  ", &all, None),
    ] {
        let budget_txt = if let Some(lim) = budget {
            let ratio = s.total_usd / lim;
            format!(
                "  {} {:>5.1}% of {}",
                progress_bar(ratio, 10, false),
                ratio * 100.0,
                format_usd(lim)
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "  \x1b[1m{}\x1b[0m  {:>8}  (Sub {:>7})  {}↑ {}↓  {} sess{}\n",
            lbl,
            format_usd(s.total_usd),
            format_usd(s.subagent_usd),
            format_tokens(s.input_tokens),
            format_tokens(s.output_tokens),
            s.session_count,
            budget_txt
        ));
    }

    out.push_str(&format!("\n  Cache Hit Ratio: {:.1}%\n", cache_pct));

    out.push_str("\n\x1b[1mDaily Spend Trend:\x1b[0m\n");
    for k in &day_keys {
        let usd = ledger.daily.get(k).map(|d| d.total_usd).unwrap_or(0.0);
        let ratio = (usd / max_day_usd).clamp(0.0, 1.0);
        out.push_str(&format!(
            "  {}  {}  {:>8}\n",
            k,
            progress_bar(ratio, 20, false),
            format_usd(usd)
        ));
    }

    if !projects_vec.is_empty() {
        out.push_str("\n\x1b[1mTop Projects:\x1b[0m\n");
        for (proj, usd, toks, cnt) in projects_vec.iter().take(6) {
            out.push_str(&format!(
                "  {:<24} {:>8}  ({} tok · {} sessions)\n",
                proj,
                format_usd(*usd),
                format_tokens(*toks),
                cnt
            ));
        }
    }

    if !ledger.quotas.is_empty() {
        out.push('\n');
        out.push_str(&render_usage_quotas(
            &ledger.quotas,
            ledger.quotas_updated_ts,
            ReportFormat::Terminal,
        ));
    }

    out
}

/// Renders `/usage`-style 5-Hour & Weekly quota bars grouped by model pool.
pub fn render_usage_quotas(
    quotas: &[QuotaBucket],
    updated_ts: i64,
    format: ReportFormat,
) -> String {
    let now = unix_secs_now();
    if format == ReportFormat::Json {
        let arr: Vec<JsonValue> = quotas
            .iter()
            .map(|q| {
                let mut m = BTreeMap::new();
                m.insert("id".into(), JsonValue::String(q.id.clone()));
                m.insert("group".into(), JsonValue::String(q.group.clone()));
                m.insert("window".into(), JsonValue::String(q.window.clone()));
                m.insert(
                    "remaining_percentage".into(),
                    JsonValue::Number((q.remaining_fraction * 1000.0).round() / 10.0),
                );
                if let Some(s) = q.effective_reset_secs(now) {
                    m.insert("reset_in_seconds".into(), JsonValue::Number(s as f64));
                    m.insert("reset_in".into(), JsonValue::String(format_countdown(s)));
                }
                if let Some(rt) = &q.reset_time {
                    m.insert("reset_time".into(), JsonValue::String(rt.clone()));
                }
                m.insert("disabled".into(), JsonValue::Bool(q.disabled));
                JsonValue::Object(m)
            })
            .collect();
        let mut root = BTreeMap::new();
        root.insert("updated_ts".into(), JsonValue::Number(updated_ts as f64));
        root.insert("quotas".into(), JsonValue::Array(arr));
        return to_json_pretty(&JsonValue::Object(root));
    }

    if quotas.is_empty() {
        return "No quota data available yet. Run `oh-my-agy usage` outside sandbox or start an `agy` session.".to_string();
    }

    if format == ReportFormat::Markdown {
        let mut out = String::new();
        out.push_str("### 🔋 Model Quota Pools (5-Hour & Weekly)\n\n");
        out.push_str("| Model Group | Window | Remaining | Used | Reset |\n");
        out.push_str("| :--- | :--- | ---: | ---: | :--- |\n");
        for q in quotas {
            let rem = q.remaining_fraction * 100.0;
            let used = (1.0 - q.remaining_fraction) * 100.0;
            let win = if q.is_5h() {
                "5-Hour Rolling"
            } else if q.is_weekly() {
                "Weekly"
            } else {
                q.window.as_str()
            };
            let reset = if q.disabled {
                "Disabled".to_string()
            } else if let Some(s) = q.effective_reset_secs(now) {
                format!("in {}", format_countdown(s))
            } else {
                "Ready (unused)".to_string()
            };
            out.push_str(&format!(
                "| **{}** | {} | `{:.1}%` | `{:.1}%` | {} |\n",
                q.group, win, rem, used, reset
            ));
        }
        if quotas.iter().any(is_quota_exhausted) {
            out.push_str(&format!("\n> ⚠️ {}\n", QUOTA_EXHAUSTED_WARNING));
        }
        return out;
    }

    let mut out = String::new();
    out.push_str("\x1b[1;38;5;81m╔══════════════════════════════════════════════════════════════╗\x1b[0m\n");
    out.push_str("\x1b[1;38;5;81m║         🔋 Antigravity Quota Pools (5-Hour & Weekly)         ║\x1b[0m\n");
    out.push_str("\x1b[1;38;5;81m╚══════════════════════════════════════════════════════════════╝\x1b[0m\n");

    let mut last_group = String::new();
    for q in quotas {
        if q.group != last_group {
            out.push_str(&format!("\n  \x1b[1m{}\x1b[0m\n", q.group));
            last_group = q.group.clone();
        }
        let win_lbl = if q.is_5h() {
            "5-Hour Limit"
        } else if q.is_weekly() {
            "Weekly Limit"
        } else {
            q.window.as_str()
        };
        if q.disabled {
            out.push_str(&format!("    {:<14} \x1b[2mDisabled\x1b[0m\n", win_lbl));
            continue;
        }
        let rem_pct = q.remaining_fraction * 100.0;
        let used_ratio = 1.0 - q.remaining_fraction;
        let col = color_for_ratio(used_ratio);
        let bar = progress_bar(q.remaining_fraction, 20, false);
        let reset = q
            .effective_reset_secs(now)
            .map(|s| format!("resets in {}", format_countdown(s)))
            .unwrap_or_else(|| "ready (unused)".to_string());
        out.push_str(&format!(
            "    {:<14} {}{}\x1b[0m  {}{:>5.1}%\x1b[0m  \x1b[2m{}\x1b[0m\n",
            win_lbl, col, bar, col, rem_pct, reset
        ));
    }
    if quotas.iter().any(is_quota_exhausted) {
        out.push_str(&format!(
            "\n  \x1b[1;38;5;196m⚠️ {}\x1b[0m\n",
            QUOTA_EXHAUSTED_WARNING
        ));
    }
    out
}

pub fn render_transcript_report(
    path: &str,
    stats: &TranscriptStats,
    format: ReportFormat,
) -> String {
    if format == ReportFormat::Json {
        let mut root = BTreeMap::new();
        root.insert("path".into(), JsonValue::String(path.to_string()));
        root.insert("turns".into(), JsonValue::Number(stats.turns as f64));
        root.insert(
            "input_tokens".into(),
            JsonValue::Number(stats.input_tokens as f64),
        );
        root.insert(
            "cache_read_tokens".into(),
            JsonValue::Number(stats.cache_read_tokens as f64),
        );
        root.insert(
            "output_tokens".into(),
            JsonValue::Number(stats.output_tokens as f64),
        );
        root.insert(
            "estimated_usd".into(),
            JsonValue::Number(stats.estimated_usd),
        );
        return to_json_pretty(&JsonValue::Object(root));
    }

    let cache_denom = (stats.input_tokens + stats.cache_read_tokens).max(1);
    let cache_pct = (stats.cache_read_tokens as f64 / cache_denom as f64) * 100.0;

    if format == ReportFormat::Markdown {
        let mut out = String::new();
        out.push_str("## 📊 Transcript Usage Breakdown\n\n");
        out.push_str(&format!("- **File**: `{}`\n", path));
        out.push_str(&format!("- **Model Steps**: `{}`\n", stats.turns));
        out.push_str(&format!(
            "- **Tokens**: `{} input` · `{} cache read ({:.1}%)` · `{} output`\n",
            format_tokens(stats.input_tokens),
            format_tokens(stats.cache_read_tokens),
            cache_pct,
            format_tokens(stats.output_tokens)
        ));
        out.push_str(&format!(
            "- **Estimated Cost**: **{}**\n\n",
            format_usd(stats.estimated_usd)
        ));
        if !stats.per_model.is_empty() {
            out.push_str("| Model | Steps | Input | Cache Read | Output | Est. USD |\n| :--- | ---: | ---: | ---: | ---: | ---: |\n");
            for (m, u) in &stats.per_model {
                out.push_str(&format!(
                    "| `{}` | {} | {} | {} | {} | {} |\n",
                    m,
                    u.turns,
                    format_tokens(u.input_tokens),
                    format_tokens(u.cache_read_tokens),
                    format_tokens(u.output_tokens),
                    format_usd(u.estimated_usd)
                ));
            }
        }
        return out;
    }

    let mut out = format!(
        "Transcript: {}\n  Steps: {} | Est. Cost: {}\n  Tokens: {} in / {} cache ({:.1}%) / {} out\n",
        path,
        stats.turns,
        format_usd(stats.estimated_usd),
        format_tokens(stats.input_tokens),
        format_tokens(stats.cache_read_tokens),
        cache_pct,
        format_tokens(stats.output_tokens)
    );
    for (m, u) in &stats.per_model {
        out.push_str(&format!(
            "  - {:<28} {:>3} steps | {} in | {} cache | {} out | {}\n",
            m,
            u.turns,
            format_tokens(u.input_tokens),
            format_tokens(u.cache_read_tokens),
            format_tokens(u.output_tokens),
            format_usd(u.estimated_usd)
        ));
    }
    out
}
