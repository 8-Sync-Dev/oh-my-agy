use std::path::Path;

use crate::ledger::Ledger;
use crate::mission::Mission;
use crate::payload::StatusPayload;
use crate::statusline::format_usd;

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 2 {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Renders a single plain-text line for `agy` CLI `title.command` (no ANSI escape sequences).
pub fn render_title(p: &StatusPayload, ledger: &Ledger) -> String {
    let today_usd = ledger.summary_today().total_usd.max(p.total_usd);
    let project = p.project_name();
    let title_part = if !p.conversation_title.is_empty() {
        truncate(&p.conversation_title, 42)
    } else {
        match p.agent_state.as_str() {
            "working" | "thinking" | "tool_use" | "tool" | "reviewing" => "Working".to_string(),
            "error" => "Error".to_string(),
            _ => "Ready".to_string(),
        }
    };

    let sess = format_usd(p.total_usd);
    let m_prefix = if !p.cwd.is_empty() {
        Mission::find_for_cwd(Path::new(&p.cwd))
            .filter(|(_, m)| m.is_active())
            .map(|(_, m)| format!("🎯 {}/{} · ", m.loops_used, m.max_loops))
            .unwrap_or_default()
    } else {
        String::new()
    };

    match p.agent_state.as_str() {
        "working" | "thinking" | "tool_use" | "tool" | "reviewing" => {
            if p.used_percentage > 0.0 {
                format!(
                    "⚡ [{}{} · Ctx {:.0}%] {} — {}",
                    m_prefix, sess, p.used_percentage, project, title_part
                )
            } else {
                format!("⚡ [{}{}] {} — {}", m_prefix, sess, project, title_part)
            }
        }
        "error" => format!("❌ [{}{}] {} — {}", m_prefix, sess, project, title_part),
        _ => format!(
            "🟢 [{}{} · Today {}] {} — {}",
            m_prefix,
            sess,
            format_usd(today_usd),
            project,
            title_part
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statusline::sample_payload;

    #[test]
    fn title_has_no_ansi_escapes() {
        let mut p = sample_payload();
        let ledger = Ledger::default();
        let working = render_title(&p, &ledger);
        assert!(working.starts_with("⚡"));
        assert!(!working.contains('\x1b'));

        p.agent_state = "idle".into();
        let idle = render_title(&p, &ledger);
        assert!(idle.starts_with("🟢"));
        assert!(idle.contains("Today"));
    }
}
