use std::path::Path;

use crate::config::{OhMyAgyConfig, Theme};
use crate::ledger::Ledger;
use crate::mission::Mission;
use crate::payload::{read_git_branch, QuotaBucket, StatusPayload};
use crate::time_util::{format_countdown, unix_secs_now};

const RESET: &str = "\x1b[0m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const CYAN: &str = "\x1b[38;5;81m";
const MAGENTA: &str = "\x1b[38;5;177m";
const BLUE: &str = "\x1b[38;5;75m";
const GRAY: &str = "\x1b[38;5;244m";

fn no_color() -> bool {
    std::env::var_os("NO_COLOR").is_some()
}

pub fn format_usd(usd: f64) -> String {
    let v = if usd.is_finite() && usd > 0.0 { usd } else { 0.0 };
    if v == 0.0 {
        "$0.0000".to_string()
    } else if v < 0.10 {
        format!("${:.4}", v)
    } else if v < 1.0 {
        format!("${:.3}", v)
    } else {
        format!("${:.2}", v)
    }
}

pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        format!("{}", n)
    }
}

pub fn color_for_ratio(ratio: f64) -> &'static str {
    if ratio >= 0.95 {
        "\x1b[1;38;5;196m"
    } else if ratio >= 0.80 {
        "\x1b[38;5;208m"
    } else if ratio >= 0.50 {
        "\x1b[38;5;220m"
    } else {
        "\x1b[38;5;84m"
    }
}

fn paint(text: &str, code: &str, plain: bool) -> String {
    if plain || code.is_empty() {
        text.to_string()
    } else {
        format!("{}{}{}", code, text, RESET)
    }
}

pub fn progress_bar(ratio: f64, width: usize, ascii: bool) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    if ascii {
        format!("[{}{}]", "#".repeat(filled), ".".repeat(empty))
    } else {
        format!("{}{}", "█".repeat(filled), "░".repeat(empty))
    }
}

fn term_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&w| w >= 40)
        .unwrap_or(120)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 2 {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub const QUOTA_EXHAUSTED_THRESHOLD: f64 = 0.01;
pub const QUOTA_RECOVERY_THRESHOLD: f64 = 0.05;
pub const QUOTA_EXHAUSTED_WARNING: &str = "Quota 0% -> use fallback (GLM/other) until reset";

pub fn model_uses_3p(model_name: &str) -> bool {
    let m = model_name.to_lowercase();
    m.contains("claude")
        || m.contains("sonnet")
        || m.contains("opus")
        || m.contains("haiku")
        || m.contains("gpt")
}

pub fn is_quota_exhausted(q: &QuotaBucket) -> bool {
    !q.disabled && (q.is_5h() || q.is_weekly()) && q.remaining_fraction <= QUOTA_EXHAUSTED_THRESHOLD
}

pub fn has_exhausted_quota(quotas: &[&QuotaBucket]) -> bool {
    quotas.iter().copied().any(is_quota_exhausted)
}

pub fn exhausted_buckets_for_model<'a>(
    quotas: &'a [QuotaBucket],
    model_name: &str,
) -> Vec<&'a QuotaBucket> {
    let pool: Vec<&QuotaBucket> = if model_name.trim().is_empty() {
        quotas.iter().filter(|q| !q.disabled).collect()
    } else {
        let want_3p = model_uses_3p(model_name);
        let mut filtered: Vec<&QuotaBucket> = quotas
            .iter()
            .filter(|q| !q.disabled && q.is_3p() == want_3p)
            .collect();
        if filtered.is_empty() {
            filtered = quotas.iter().filter(|q| !q.disabled).collect();
        }
        filtered
    };
    pool.into_iter().filter(|q| is_quota_exhausted(q)).collect()
}

/// Picks `[5h, weekly]` buckets for the active model group (`Gemini Models` vs `Claude and GPT models`),
/// falling back to cached ledger quotas when the current payload omits `quota`.
pub fn select_active_group_quotas<'a>(
    p: &'a StatusPayload,
    fallback: &'a [QuotaBucket],
) -> Vec<&'a QuotaBucket> {
    let src: &[QuotaBucket] = if !p.quotas.is_empty() {
        &p.quotas
    } else {
        fallback
    };
    let want_3p = model_uses_3p(&p.model_name);
    let mut active: Vec<&QuotaBucket> = src
        .iter()
        .filter(|q| !q.disabled && q.is_3p() == want_3p)
        .collect();
    if active.is_empty() {
        active = src.iter().filter(|q| !q.disabled).collect();
    }

    let mut ordered = Vec::new();
    if let Some(q5) = active.iter().find(|q| q.is_5h()) {
        ordered.push(*q5);
    }
    if let Some(qwk) = active.iter().find(|q| q.is_weekly()) {
        if !ordered.iter().any(|x| x.id == qwk.id) {
            ordered.push(*qwk);
        }
    }
    if ordered.is_empty() {
        ordered.extend(active.into_iter().take(2));
    }
    ordered
}

fn bucket_short_label(q: &QuotaBucket) -> String {
    if q.is_5h() {
        "5h".to_string()
    } else if q.is_weekly() {
        "wk".to_string()
    } else {
        q.id.strip_prefix("gemini-")
            .or_else(|| q.id.strip_prefix("3p-"))
            .unwrap_or(&q.id)
            .to_string()
    }
}

fn format_bucket_inline(q: &QuotaBucket, now_secs: i64, show_reset: bool, plain: bool) -> String {
    let pct = (q.remaining_fraction * 100.0).clamp(0.0, 100.0);
    let used_ratio = 1.0 - q.remaining_fraction;
    let lbl = bucket_short_label(q);
    let reset = if show_reset {
        q.effective_reset_secs(now_secs)
            .map(|s| format!(" (↻ {})", format_countdown(s)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let raw = format!("{}:{:.1}%{}", lbl, pct, reset);
    paint(&raw, color_for_ratio(used_ratio), plain)
}

fn format_dual_quotas(
    buckets: &[&QuotaBucket],
    now_secs: i64,
    show_reset: bool,
    plain: bool,
) -> Option<String> {
    if buckets.is_empty() {
        return None;
    }
    let sep = paint(" · ", GRAY, plain);
    let parts: Vec<String> = buckets
        .iter()
        .map(|q| format_bucket_inline(q, now_secs, show_reset, plain))
        .collect();
    Some(parts.join(&sep))
}

pub fn render_statusline(p: &StatusPayload, ledger: &Ledger, cfg: &OhMyAgyConfig) -> String {
    let plain = no_color() || cfg.theme == Theme::Minimal;
    let width = term_width();
    let now_secs = unix_secs_now();
    let today_usd = ledger.summary_today().total_usd.max(p.total_usd);
    let month_usd = ledger.summary_current_month().total_usd.max(today_usd);
    let active_quotas = select_active_group_quotas(p, &ledger.quotas);
    let git_branch = if cfg.display.show_git && !p.cwd.is_empty() {
        read_git_branch(Path::new(&p.cwd))
    } else {
        None
    };
    let mission_badge = if !p.cwd.is_empty() {
        Mission::find_for_cwd(Path::new(&p.cwd))
            .filter(|(_, m)| m.is_active())
            .map(|(_, m)| format!("M:{}/{}", m.loops_used, m.max_loops))
    } else {
        None
    };

    let base = match cfg.theme {
        Theme::Minimal => render_minimal(p, today_usd, &active_quotas, now_secs, cfg, git_branch.as_deref()),
        Theme::Compact => render_compact(
            p,
            today_usd,
            &active_quotas,
            now_secs,
            cfg,
            git_branch.as_deref(),
            plain,
            width,
        ),
        Theme::Dashboard => render_dashboard(
            p,
            today_usd,
            month_usd,
            &active_quotas,
            now_secs,
            cfg,
            git_branch.as_deref(),
            plain,
            width,
        ),
        Theme::Powerline => render_powerline(
            p,
            today_usd,
            &active_quotas,
            now_secs,
            cfg,
            git_branch.as_deref(),
            plain,
            width,
        ),
    };

    if let Some(mb) = mission_badge {
        if plain {
            format!("mission {} | {}", mb, base)
        } else if cfg.theme == Theme::Powerline {
            format!("\x1b[48;5;93m\x1b[38;5;255m 🎯 {} \x1b[0m {}", mb, base)
        } else {
            format!("🎯 {} {} {}", paint(&mb, MAGENTA, plain), paint("│", GRAY, plain), base)
        }
    } else {
        base
    }
}

fn render_minimal(
    p: &StatusPayload,
    today_usd: f64,
    quotas: &[&QuotaBucket],
    now_secs: i64,
    cfg: &OhMyAgyConfig,
    git: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    let mut cost_str = format!("cost {}", format_usd(p.total_usd));
    if cfg.display.show_subagent_cost && p.subagent_usd > 0.0 {
        cost_str.push_str(&format!(" (sub {})", format_usd(p.subagent_usd)));
    }
    parts.push(cost_str);

    if cfg.display.show_today_cost {
        if let Some(lim) = cfg.budgets.daily_usd {
            parts.push(format!("today {}/{}", format_usd(today_usd), format_usd(lim)));
        } else {
            parts.push(format!("today {}", format_usd(today_usd)));
        }
    }

    if cfg.display.show_context && (p.context_window_size > 0 || p.used_percentage > 0.0) {
        let ratio = p.used_percentage / 100.0;
        parts.push(format!(
            "ctx {} {:.1}%",
            progress_bar(ratio, 8, true),
            p.used_percentage
        ));
    }

    if cfg.display.show_quota && !quotas.is_empty() {
        let qparts: Vec<String> = quotas
            .iter()
            .map(|q| {
                let pct = q.remaining_fraction * 100.0;
                let reset = q
                    .effective_reset_secs(now_secs)
                    .map(|s| format!("({})", format_countdown(s)))
                    .unwrap_or_default();
                format!("{}:{:.1}%{}", bucket_short_label(q), pct, reset)
            })
            .collect();
        parts.push(qparts.join(" "));
        if has_exhausted_quota(quotas) {
            parts.push(QUOTA_EXHAUSTED_WARNING.to_string());
        }
    }

    if let Some(b) = git {
        parts.push(format!("git:{}", truncate_chars(b, 20)));
    }

    parts.join(" | ")
}

#[allow(clippy::too_many_arguments)]
fn render_compact(
    p: &StatusPayload,
    today_usd: f64,
    quotas: &[&QuotaBucket],
    now_secs: i64,
    cfg: &OhMyAgyConfig,
    git: Option<&str>,
    plain: bool,
    width: usize,
) -> String {
    let sep = paint(" │ ", GRAY, plain);
    let mut parts = Vec::new();

    // 1. Live session cost (+ subagent cost)
    let sess_ratio = cfg
        .budgets
        .session_usd
        .map(|lim| p.total_usd / lim)
        .unwrap_or(0.0);
    let est_mark = if p.cost_estimated { "~" } else { "" };
    let mut cost_seg = format!(
        "💰 {}{}",
        est_mark,
        paint(&format_usd(p.total_usd), color_for_ratio(sess_ratio), plain)
    );
    if cfg.display.show_subagent_cost && p.subagent_usd > 0.0 {
        cost_seg.push_str(&format!(
            " {}",
            paint(
                &format!("(🤖 {})", format_usd(p.subagent_usd)),
                MAGENTA,
                plain
            )
        ));
    }
    parts.push(cost_seg);

    // 2. Cumulative today spend
    if cfg.display.show_today_cost {
        let day_ratio = cfg
            .budgets
            .daily_usd
            .map(|lim| today_usd / lim)
            .unwrap_or(0.0);
        let day_text = if let Some(lim) = cfg.budgets.daily_usd {
            format!("{}/{}", format_usd(today_usd), format_usd(lim))
        } else {
            format_usd(today_usd)
        };
        parts.push(format!(
            "📅 {}",
            paint(&day_text, color_for_ratio(day_ratio), plain)
        ));
    }

    // 3. Context window progress bar + token breakdown
    if cfg.display.show_context && (p.context_window_size > 0 || p.used_percentage > 0.0) {
        let ratio = (p.used_percentage / 100.0).clamp(0.0, 1.0);
        let bar = paint(&progress_bar(ratio, 8, false), color_for_ratio(ratio), plain);
        let pct = paint(
            &format!("{:.1}%", p.used_percentage),
            color_for_ratio(ratio),
            plain,
        );
        if width >= 120 && p.context_window_size > 0 {
            let tok_detail = paint(
                &format!(
                    "({}↑ {}↓/{})",
                    format_tokens(p.input_tokens),
                    format_tokens(p.output_tokens),
                    format_tokens(p.context_window_size)
                ),
                DIM,
                plain,
            );
            parts.push(format!("🧠 {} {} {}", bar, pct, tok_detail));
        } else {
            parts.push(format!("🧠 {} {}", bar, pct));
        }
    }

    // 4. Dual 5h + Weekly Quota pools (matching `/usage`)
    if cfg.display.show_quota {
        let show_reset = width >= 100;
        if let Some(qstr) = format_dual_quotas(quotas, now_secs, show_reset, plain) {
            parts.push(format!("🔋 {}", qstr));
            if has_exhausted_quota(quotas) {
                parts.push(paint(
                    &format!("⚠️ {}", QUOTA_EXHAUSTED_WARNING),
                    "\x1b[1;38;5;196m",
                    plain,
                ));
            }
        }
    }

    // 5. Git branch
    if width >= 95 {
        if let Some(b) = git {
            parts.push(format!("🌿 {}", paint(&truncate_chars(b, 20), CYAN, plain)));
        }
    }

    parts.join(&sep)
}

#[allow(clippy::too_many_arguments)]
fn render_dashboard(
    p: &StatusPayload,
    today_usd: f64,
    month_usd: f64,
    quotas: &[&QuotaBucket],
    now_secs: i64,
    cfg: &OhMyAgyConfig,
    git: Option<&str>,
    plain: bool,
    width: usize,
) -> String {
    let sep = paint(" │ ", GRAY, plain);

    let (state_icon, state_label, state_col) = match p.agent_state.as_str() {
        "working" | "thinking" | "tool_use" | "tool" | "reviewing" => {
            ("⚡", p.agent_state.to_uppercase(), "\x1b[1;38;5;220m")
        }
        "error" => ("❌", "ERROR".to_string(), "\x1b[1;38;5;196m"),
        _ => ("🟢", "IDLE".to_string(), "\x1b[38;5;84m"),
    };

    let mut line1 = Vec::new();
    line1.push(format!(
        "{} {}",
        state_icon,
        paint(&state_label, state_col, plain)
    ));

    if !p.model_name.is_empty() {
        let mut m = p.model_name.clone();
        if !p.effort.is_empty() && !m.to_lowercase().contains(&p.effort.to_lowercase()) {
            m.push_str(&format!(" ({})", p.effort));
        }
        if !p.plan_tier.is_empty() {
            m.push_str(&format!(" [{}]", p.plan_tier));
        }
        line1.push(format!("🤖 {}", paint(&m, BLUE, plain)));
    }

    let proj = p.project_name();
    let proj_seg = if let Some(b) = git {
        format!(
            "📁 {} {}",
            paint(&proj, BOLD, plain),
            paint(&format!("(🌿 {})", truncate_chars(b, 18)), CYAN, plain)
        )
    } else {
        format!("📁 {}", paint(&proj, BOLD, plain))
    };
    line1.push(proj_seg);

    if width >= 100 && !p.conversation_title.is_empty() {
        line1.push(format!(
            "💬 {}",
            paint(&truncate_chars(&p.conversation_title, 32), DIM, plain)
        ));
    }

    // Line 2: Cost + Today + 30d + Context + Dual 5h/Weekly Quotas
    let mut line2 = Vec::new();
    let sess_ratio = cfg
        .budgets
        .session_usd
        .map(|lim| p.total_usd / lim)
        .unwrap_or(0.0);
    let mut cost_seg = format!(
        "💰 Session {}",
        paint(&format_usd(p.total_usd), color_for_ratio(sess_ratio), plain)
    );
    if cfg.display.show_subagent_cost && p.subagent_usd > 0.0 {
        cost_seg.push_str(&format!(
            " {}",
            paint(&format!("(Sub {})", format_usd(p.subagent_usd)), MAGENTA, plain)
        ));
    }
    line2.push(cost_seg);

    let day_ratio = cfg
        .budgets
        .daily_usd
        .map(|lim| today_usd / lim)
        .unwrap_or(0.0);
    let day_seg = if let Some(lim) = cfg.budgets.daily_usd {
        format!(
            "📅 Today {}",
            paint(
                &format!(
                    "{}/{} ({:.0}%)",
                    format_usd(today_usd),
                    format_usd(lim),
                    (day_ratio * 100.0).min(999.0)
                ),
                color_for_ratio(day_ratio),
                plain
            )
        )
    } else {
        format!(
            "📅 Today {}",
            paint(&format_usd(today_usd), "\x1b[38;5;84m", plain)
        )
    };
    line2.push(day_seg);

    if width >= 120 {
        line2.push(format!(
            "📆 30d {}",
            paint(&format_usd(month_usd), CYAN, plain)
        ));
    }

    if cfg.display.show_context && (p.context_window_size > 0 || p.used_percentage > 0.0) {
        let ratio = (p.used_percentage / 100.0).clamp(0.0, 1.0);
        let bar = paint(&progress_bar(ratio, 8, false), color_for_ratio(ratio), plain);
        let pct = paint(
            &format!("{:.1}%", p.used_percentage),
            color_for_ratio(ratio),
            plain,
        );
        line2.push(format!(
            "🧠 {} {} {}",
            bar,
            pct,
            paint(
                &format!(
                    "({}/{})",
                    format_tokens(p.input_tokens + p.output_tokens),
                    format_tokens(p.context_window_size)
                ),
                DIM,
                plain
            )
        ));
    }

    if cfg.display.show_quota {
        if let Some(qstr) = format_dual_quotas(quotas, now_secs, true, plain) {
            line2.push(format!("🔋 {}", qstr));
            if has_exhausted_quota(quotas) {
                line2.push(paint(
                    &format!("⚠️ {}", QUOTA_EXHAUSTED_WARNING),
                    "\x1b[1;38;5;196m",
                    plain,
                ));
            }
        }
    }

    format!("{}\n{}", line1.join(&sep), line2.join(&sep))
}

#[allow(clippy::too_many_arguments)]
fn render_powerline(
    p: &StatusPayload,
    today_usd: f64,
    quotas: &[&QuotaBucket],
    now_secs: i64,
    cfg: &OhMyAgyConfig,
    git: Option<&str>,
    plain: bool,
    width: usize,
) -> String {
    if plain {
        return render_minimal(p, today_usd, quotas, now_secs, cfg, git);
    }
    let pill = |bg: u8, fg: u8, text: &str| -> String {
        format!("\x1b[48;5;{}m\x1b[38;5;{}m {} \x1b[0m", bg, fg, text)
    };

    let mut pills = Vec::new();
    let sess_bg = match cfg.budgets.session_usd.map(|l| p.total_usd / l).unwrap_or(0.0) {
        r if r >= 0.95 => 160,
        r if r >= 0.80 => 166,
        _ => 28,
    };
    let mut cost_lbl = format!("💰 {}", format_usd(p.total_usd));
    if cfg.display.show_subagent_cost && p.subagent_usd > 0.0 {
        cost_lbl.push_str(&format!(" +🤖{}", format_usd(p.subagent_usd)));
    }
    pills.push(pill(sess_bg, 255, &cost_lbl));

    if cfg.display.show_today_cost {
        let day_lbl = if let Some(lim) = cfg.budgets.daily_usd {
            format!("📅 {}/{}", format_usd(today_usd), format_usd(lim))
        } else {
            format!("📅 {}", format_usd(today_usd))
        };
        pills.push(pill(24, 255, &day_lbl));
    }

    if cfg.display.show_context && (p.context_window_size > 0 || p.used_percentage > 0.0) {
        let ratio = (p.used_percentage / 100.0).clamp(0.0, 1.0);
        let ctx_bg = if ratio >= 0.85 {
            160
        } else if ratio >= 0.60 {
            136
        } else {
            54
        };
        pills.push(pill(
            ctx_bg,
            255,
            &format!("🧠 {} {:.1}%", progress_bar(ratio, 6, false), p.used_percentage),
        ));
    }

    if cfg.display.show_quota && !quotas.is_empty() {
        let min_rem = quotas
            .iter()
            .map(|q| q.remaining_fraction)
            .fold(1.0f64, f64::min);
        let q_bg = if min_rem <= 0.15 {
            160
        } else if min_rem <= 0.30 {
            136
        } else {
            23
        };
        let qparts: Vec<String> = quotas
            .iter()
            .map(|q| {
                let pct = q.remaining_fraction * 100.0;
                let reset = q
                    .effective_reset_secs(now_secs)
                    .map(|s| format!(" ↻{}", format_countdown(s)))
                    .unwrap_or_default();
                format!("{}:{:.1}%{}", bucket_short_label(q), pct, reset)
            })
            .collect();
        pills.push(pill(q_bg, 255, &format!("🔋 {}", qparts.join(" · "))));
        if has_exhausted_quota(quotas) {
            pills.push(pill(160, 255, &format!("⚠️ {}", QUOTA_EXHAUSTED_WARNING)));
        }
    }

    if width >= 100 {
        if let Some(b) = git {
            pills.push(pill(238, 81, &format!("🌿 {}", truncate_chars(b, 18))));
        }
    }

    pills.join(" ")
}

pub fn sample_payload() -> StatusPayload {
    StatusPayload {
        conversation_id: "sample-preview".into(),
        conversation_title: "Real-time Usage & Cost HUD".into(),
        cwd: "/home/alexng/tools/oh-my-agy".into(),
        model_name: "Gemini 4 Carbon (Medium)".into(),
        effort: "medium".into(),
        agent_state: "working".into(),
        plan_tier: "Pro".into(),
        input_tokens: 88_244,
        output_tokens: 61_074,
        cache_read_tokens: 42_100,
        context_window_size: 1_048_576,
        used_percentage: 14.24,
        quotas: vec![
            QuotaBucket {
                id: "gemini-5h".into(),
                group: "Gemini Models".into(),
                window: "5h".into(),
                remaining_fraction: 0.842,
                reset_in_seconds: Some(9_480),
                reset_time: None,
                disabled: false,
            },
            QuotaBucket {
                id: "gemini-weekly".into(),
                group: "Gemini Models".into(),
                window: "weekly".into(),
                remaining_fraction: 0.9378,
                reset_in_seconds: Some(560_580),
                reset_time: None,
                disabled: false,
            },
            QuotaBucket {
                id: "3p-5h".into(),
                group: "Claude and GPT models".into(),
                window: "5h".into(),
                remaining_fraction: 1.0,
                reset_in_seconds: None,
                reset_time: None,
                disabled: false,
            },
            QuotaBucket {
                id: "3p-weekly".into(),
                group: "Claude and GPT models".into(),
                window: "weekly".into(),
                remaining_fraction: 1.0,
                reset_in_seconds: None,
                reset_time: None,
                disabled: false,
            },
        ],
        total_usd: 0.4213,
        subagent_usd: 0.0520,
        has_cost: true,
        cost_estimated: false,
    }
}

pub fn render_preview() -> String {
    let sample = sample_payload();
    let mut ledger = Ledger::default();
    ledger.record_status(&sample);
    if let Some(d) = ledger.daily.values_mut().next() {
        d.total_usd = 1.84;
    }

    let mut out = String::new();
    out.push_str("oh-my-agy HUD Theme Preview (5h + Weekly Quota & Live Cost):\n\n");
    for theme in [
        Theme::Compact,
        Theme::Dashboard,
        Theme::Powerline,
        Theme::Minimal,
    ] {
        let mut cfg = OhMyAgyConfig::default();
        cfg.theme = theme;
        out.push_str(&format!(
            "[{}]\n{}\n\n",
            theme.as_str(),
            render_statusline(&sample, &ledger, &cfg)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_themes_with_both_5h_and_weekly_quotas() {
        let sample = sample_payload();
        let ledger = Ledger::default();
        for theme in [
            Theme::Compact,
            Theme::Dashboard,
            Theme::Powerline,
            Theme::Minimal,
        ] {
            let mut cfg = OhMyAgyConfig::default();
            cfg.theme = theme;
            let rendered = render_statusline(&sample, &ledger, &cfg);
            assert!(rendered.contains("$0.421"));
            assert!(rendered.contains("14.2%"));
            assert!(rendered.contains("5h:84.2%"));
            assert!(rendered.contains("wk:93.8%"));
            assert!(!rendered.contains(QUOTA_EXHAUSTED_WARNING));
        }
    }

    #[test]
    fn renders_quota_exhaustion_fallback_warning_when_5h_or_weekly_le_1pct() {
        let mut p = sample_payload();
        p.quotas[0].remaining_fraction = 0.009; // 0.9% <= 1% on gemini-5h
        let ledger = Ledger::default();

        for theme in [
            Theme::Compact,
            Theme::Dashboard,
            Theme::Powerline,
            Theme::Minimal,
        ] {
            let mut cfg = OhMyAgyConfig::default();
            cfg.theme = theme;
            let rendered = render_statusline(&p, &ledger, &cfg);
            assert!(
                rendered.contains(QUOTA_EXHAUSTED_WARNING),
                "theme {:?} missing quota exhaustion warning: {}",
                theme,
                rendered
            );
        }

        // Disabled exhausted bucket must NOT trigger warning
        let mut p_dis = sample_payload();
        p_dis.quotas[0].remaining_fraction = 0.0;
        p_dis.quotas[0].disabled = true;
        let cfg = OhMyAgyConfig::default();
        assert!(!render_statusline(&p_dis, &ledger, &cfg).contains(QUOTA_EXHAUSTED_WARNING));

        // Active Claude model ignores exhausted Gemini bucket when 3p is healthy, and warns when 3p hits 0%
        let mut p_claude = sample_payload();
        p_claude.model_name = "Claude Opus 4.6".into();
        p_claude.quotas[0].remaining_fraction = 0.0; // gemini-5h = 0%
        p_claude.quotas[2].remaining_fraction = 0.45; // 3p-5h = 45%
        assert!(!render_statusline(&p_claude, &ledger, &cfg).contains(QUOTA_EXHAUSTED_WARNING));

        p_claude.quotas[3].remaining_fraction = 0.0; // 3p-weekly = 0%
        assert!(render_statusline(&p_claude, &ledger, &cfg).contains(QUOTA_EXHAUSTED_WARNING));
    }
}
