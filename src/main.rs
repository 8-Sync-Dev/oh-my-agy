mod bridge;
mod clean;
mod config;
mod eco;
mod hooks;
mod installer;
mod json;
mod ledger;
mod ls;
mod mission;
mod payload;
mod report;
mod statusline;
mod time_util;
mod title;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process;

use config::{resolve_data_dir, OhMyAgyConfig, Theme};
use json::{parse_json, to_json_pretty, JsonValue};
use ledger::Ledger;
use mission::{run_verify_command, Mission};
use payload::{parse_agy_usage_output, HookPayload, StatusPayload, TranscriptStats};
use report::{
    render_report, render_transcript_report, render_usage_quotas, ReportFormat, ReportPeriod,
};
use statusline::{format_usd, render_preview, render_statusline};
use time_util::unix_secs_now;
use title::render_title;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn read_stdin_string() -> String {
    let mut buf = String::new();
    let _ = io::stdin().read_to_string(&mut buf);
    buf
}

fn parse_bool_flag(s: &str) -> Result<bool, String> {
    match s.trim().to_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        _ => Err(format!("invalid boolean '{}' (expected on|off)", s)),
    }
}

fn parse_budget_opt(s: &str) -> Result<Option<f64>, String> {
    let lower = s.trim().to_lowercase();
    if matches!(lower.as_str(), "off" | "none" | "0" | "unlimited") {
        return Ok(None);
    }
    let val: f64 = lower
        .trim_start_matches('$')
        .parse()
        .map_err(|_| format!("invalid USD amount '{}'", s))?;
    if !val.is_finite() || val < 0.0 {
        return Err(format!("invalid USD amount '{}'", s));
    }
    if val == 0.0 {
        Ok(None)
    } else {
        Ok(Some(val))
    }
}

fn print_help() {
    println!(
        r#"oh-my-agy v{VERSION} — Real-Time Usage & Cost HUD for Antigravity CLI (agy)

USAGE:
  oh-my-agy [--data-dir <dir>] <COMMAND> [OPTIONS]

COMMANDS:
  statusline                 Read agy statusLine JSON on stdin and render ANSI HUD (5h + weekly quota + mission)
  title                      Read agy title JSON on stdin and render dynamic window title
  hook [event]               Handle agy lifecycle hooks (SessionStart|PreInvocation|PostInvocation|Stop)
  mission <subcommand>       Manage autonomous long-horizon Ralph-loop missions (alias: `goal`)
                             Subcommands: start "<goal>" [--verify "<cmd>"] [--max-loops N]
                                          checkpoint "<note>" | done ["<summary>"] | status | pause | resume | clear
  run "<goal>" [options]     Start a long-horizon mission & launch agy in Full YOLO autonomous mode
                             Options: --verify "<cmd>" --max-loops N --effort high --headless
  harness [on|off|status]    Enable/disable Full Autonomous Harness (Full YOLO + send-immediately steering)
  yolo [on|off|status]       Enable/disable Full YOLO mode in agy settings.json
  usage [options]            Show live 5-Hour & Weekly quota pools matching `/usage` (alias: `quota`)
                             Options: --cached, --markdown, --json
  report [options]           Show usage & cost analytics dashboard
                             Options: --period today|week|month|all, --markdown, --json
  transcript <file>          Analyze a transcript.jsonl file directly (--markdown|--json)
  preview                    Preview all 4 HUD themes in your terminal
  theme [name] [--stack on|off]
                             View or switch HUD theme (compact|dashboard|powerline|minimal)
  budget [options]           View or configure USD budgets & inline hook alerts
                             Options: --session <usd|off> --daily <usd|off> --weekly <usd|off>
                                      --monthly <usd|off> --warn-pct <1-100>
                                      --hard-stop on|off --turn-footer on|off --welcome on|off
  install [options]          Install binary & configure ~/.gemini/antigravity-cli/settings.json
                             Options: --harness --yolo --no-sync --settings-path <file> --bin-dir <dir>
  sync [options]             Bridge 8sync/OMP skills, ECC skills, slash commands & tier agents into agy-cli
                             Options: --lean --all --quiet --home <dir>
  ls [options]               List live & recent Antigravity (`agy`) + `omp` sessions (alias: `agy ls`, `/agy-ls`)
                             Options: --all --dir <path> --json --markdown
  clean <subcommand>         Fail-closed workspace & scratch cleaner (alias: `gc`, skill `/agent-clean`)
                             Subcommands: scan [--roots <p>] [--min-age 24h] [--temp-age 6h] [--e2e-age 1h] [--ego-age 7d] [--json|--markdown]
                                          apply --token <8hex> [--hard] | undo <token> | purge-trash [--older-than 7d]
  eco [options]              Eco disk, conversation DB & WSL2/Docker optimizer (skill `/agy-eco`)
                             Options: --apply [--delete-backups] --dry-run --json --markdown
  uninstall [--settings-path <file>]
                             Remove oh-my-agy statusLine/title entries from settings.json
  doctor [options]           Check installation, settings.json, config, and ledger health (alias: `status`)
"#
    );
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut data_dir_override: Option<PathBuf> = None;
    let mut args: Vec<String> = Vec::new();

    let mut i = 0;
    while i < raw_args.len() {
        if raw_args[i] == "--data-dir" {
            if let Some(val) = raw_args.get(i + 1) {
                data_dir_override = Some(PathBuf::from(val));
                i += 2;
                continue;
            } else {
                eprintln!("error: --data-dir requires a path");
                process::exit(2);
            }
        }
        args.push(raw_args[i].clone());
        i += 1;
    }

    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return;
    }
    if matches!(args[0].as_str(), "-V" | "--version") {
        println!("oh-my-agy {}", VERSION);
        return;
    }

    let data_dir = resolve_data_dir(data_dir_override.as_deref());
    let cmd = args[0].as_str();
    let rest = &args[1..];

    let exit_code = match cmd {
        "statusline" => cmd_statusline(&data_dir),
        "title" => cmd_title(&data_dir),
        "hook" => cmd_hook(&data_dir, rest),
        "mission" | "goal" => cmd_mission(rest),
        "run" => cmd_run(rest),
        "harness" => cmd_harness(rest),
        "usage" | "quota" => cmd_usage(&data_dir, rest),
        "yolo" => cmd_yolo(rest),
        "report" => cmd_report(&data_dir, rest),
        "transcript" => cmd_transcript(rest),
        "preview" => {
            print!("{}", render_preview());
            0
        }
        "theme" => cmd_theme(&data_dir, rest),
        "budget" => cmd_budget(&data_dir, rest),
        "install" => cmd_install(&data_dir, rest),
        "sync" | "sync-harness" => cmd_sync(rest),
        "ls" => ls::cmd_ls(rest),
        "agy" => ls::cmd_agy(rest),
        "clean" | "gc" => clean::cmd_clean(rest),
        "eco" => eco::cmd_eco(rest),
        "uninstall" => cmd_uninstall(rest),
        "doctor" | "status" => cmd_doctor(&data_dir, rest),
        other => {
            eprintln!("error: unknown command '{}'. Run `oh-my-agy --help`.", other);
            2
        }
    };

    if exit_code != 0 {
        process::exit(exit_code);
    }
}

fn cmd_statusline(data_dir: &Path) -> i32 {
    let raw = read_stdin_string();
    let payload = if raw.trim().is_empty() {
        StatusPayload::default()
    } else {
        match parse_json(&raw) {
            Ok(v) => StatusPayload::from_json(&v),
            Err(_) => StatusPayload::default(),
        }
    };

    let cfg = OhMyAgyConfig::load(data_dir);
    let mut ledger = Ledger::load(data_dir);
    if ledger.record_status(&payload) {
        let _ = ledger.save(data_dir);
    }

    println!("{}", render_statusline(&payload, &ledger, &cfg));
    0
}

fn cmd_title(data_dir: &Path) -> i32 {
    let raw = read_stdin_string();
    let payload = if raw.trim().is_empty() {
        StatusPayload::default()
    } else {
        match parse_json(&raw) {
            Ok(v) => StatusPayload::from_json(&v),
            Err(_) => StatusPayload::default(),
        }
    };
    // Read-only ledger access avoids write contention with statusline
    let ledger = Ledger::load(data_dir);
    println!("{}", render_title(&payload, &ledger));
    0
}

fn cmd_hook(data_dir: &Path, args: &[String]) -> i32 {
    let event_override = args.first().map(|s| s.as_str());
    let raw = read_stdin_string();
    let payload = if raw.trim().is_empty() {
        HookPayload::default()
    } else {
        match parse_json(&raw) {
            Ok(v) => HookPayload::from_json(&v),
            Err(_) => HookPayload::default(),
        }
    };
    let cfg = OhMyAgyConfig::load(data_dir);
    let out = hooks::handle_hook(event_override, &payload, data_dir, &cfg);
    println!("{}", out);
    0
}

fn cmd_report(data_dir: &Path, args: &[String]) -> i32 {
    let mut period = ReportPeriod::Week;
    let mut format = ReportFormat::Terminal;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--markdown" | "--md" => format = ReportFormat::Markdown,
            "--json" => format = ReportFormat::Json,
            "--period" => {
                if let Some(p) = args.get(i + 1).and_then(|s| ReportPeriod::from_str(s)) {
                    period = p;
                    i += 1;
                } else {
                    eprintln!("error: --period expects today|week|month|all");
                    return 2;
                }
            }
            other => {
                if let Some(p) = ReportPeriod::from_str(other) {
                    period = p;
                } else {
                    eprintln!("error: unknown report flag '{}'", other);
                    return 2;
                }
            }
        }
        i += 1;
    }

    let cfg = OhMyAgyConfig::load(data_dir);
    let ledger = Ledger::load(data_dir);
    println!("{}", render_report(&ledger, &cfg, period, format));
    0
}

fn cmd_transcript(args: &[String]) -> i32 {
    let mut path: Option<&str> = None;
    let mut format = ReportFormat::Terminal;
    for a in args {
        match a.as_str() {
            "--markdown" | "--md" => format = ReportFormat::Markdown,
            "--json" => format = ReportFormat::Json,
            s if !s.starts_with('-') && path.is_none() => path = Some(s),
            other => {
                eprintln!("error: unexpected argument '{}'", other);
                return 2;
            }
        }
    }
    let Some(p) = path else {
        eprintln!("error: usage: oh-my-agy transcript <path-to-transcript.jsonl> [--markdown|--json]");
        return 2;
    };
    match TranscriptStats::scan_file(Path::new(p)) {
        Ok(stats) => {
            println!("{}", render_transcript_report(p, &stats, format));
            0
        }
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    }
}

fn cmd_theme(data_dir: &Path, args: &[String]) -> i32 {
    let mut cfg = OhMyAgyConfig::load(data_dir);
    if args.is_empty() {
        println!(
            "Current theme: {} (stack_with_default: {})",
            cfg.theme.as_str(),
            cfg.display.stack_with_default
        );
        println!("Available themes: compact, dashboard, powerline, minimal");
        return 0;
    }

    let mut stack_changed: Option<bool> = None;
    let mut settings_path = installer::default_settings_path();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stack" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("error: --stack requires on|off");
                    return 2;
                };
                match parse_bool_flag(val) {
                    Ok(b) => {
                        cfg.display.stack_with_default = b;
                        stack_changed = Some(b);
                    }
                    Err(e) => {
                        eprintln!("error: {}", e);
                        return 2;
                    }
                }
                i += 1;
            }
            "--settings-path" => {
                if let Some(val) = args.get(i + 1) {
                    settings_path = PathBuf::from(val);
                    i += 1;
                }
            }
            name => {
                if let Some(t) = Theme::from_str(name) {
                    cfg.theme = t;
                } else {
                    eprintln!(
                        "error: unknown theme '{}' (expected compact|dashboard|powerline|minimal)",
                        name
                    );
                    return 2;
                }
            }
        }
        i += 1;
    }

    if let Err(e) = cfg.save(data_dir) {
        eprintln!("error: {}", e);
        return 1;
    }
    if let Some(stack) = stack_changed {
        let _ = installer::sync_settings_stack_flag(&settings_path, stack);
    }

    println!(
        "✓ Theme set to `{}` (stack_with_default: {})",
        cfg.theme.as_str(),
        cfg.display.stack_with_default
    );
    0
}

fn cmd_budget(data_dir: &Path, args: &[String]) -> i32 {
    let mut cfg = OhMyAgyConfig::load(data_dir);
    let fmt_opt = |o: Option<f64>| {
        o.map(format_usd).unwrap_or_else(|| "off".to_string())
    };
    if args.is_empty() {
        println!("oh-my-agy Budget & Hook Settings:");
        println!("  session_usd          : {}", fmt_opt(cfg.budgets.session_usd));
        println!("  daily_usd            : {}", fmt_opt(cfg.budgets.daily_usd));
        println!("  weekly_usd           : {}", fmt_opt(cfg.budgets.weekly_usd));
        println!("  monthly_usd          : {}", fmt_opt(cfg.budgets.monthly_usd));
        println!("  warn_pct             : {:.0}%", cfg.budgets.warn_pct);
        println!("  hard_stop            : {}", cfg.budgets.hard_stop);
        println!("  inline_budget_alerts : {}", cfg.hooks.inline_budget_alerts);
        println!("  show_turn_footer     : {}", cfg.hooks.show_turn_footer);
        println!("  show_session_welcome : {}", cfg.hooks.show_session_welcome);
        return 0;
    }

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let Some(val) = args.get(i + 1) else {
            eprintln!("error: {} requires a value", flag);
            return 2;
        };
        let res: Result<(), String> = match flag {
            "--session" => parse_budget_opt(val).map(|v| cfg.budgets.session_usd = v),
            "--daily" => parse_budget_opt(val).map(|v| cfg.budgets.daily_usd = v),
            "--weekly" => parse_budget_opt(val).map(|v| cfg.budgets.weekly_usd = v),
            "--monthly" => parse_budget_opt(val).map(|v| cfg.budgets.monthly_usd = v),
            "--warn-pct" => val
                .parse::<f64>()
                .map_err(|_| format!("invalid percentage '{}'", val))
                .map(|p| cfg.budgets.warn_pct = p.clamp(1.0, 100.0)),
            "--hard-stop" => parse_bool_flag(val).map(|b| cfg.budgets.hard_stop = b),
            "--alerts" => parse_bool_flag(val).map(|b| cfg.hooks.inline_budget_alerts = b),
            "--turn-footer" => parse_bool_flag(val).map(|b| cfg.hooks.show_turn_footer = b),
            "--welcome" => parse_bool_flag(val).map(|b| cfg.hooks.show_session_welcome = b),
            _ => Err(format!("unknown budget flag '{}'", flag)),
        };
        if let Err(e) = res {
            eprintln!("error: {}", e);
            return 2;
        }
        i += 2;
    }

    if let Err(e) = cfg.save(data_dir) {
        eprintln!("error: {}", e);
        return 1;
    }
    println!(
        "✓ Budgets updated: session={}, daily={}, weekly={}, monthly={}, warn={:.0}%, hard_stop={}, turn_footer={}",
        fmt_opt(cfg.budgets.session_usd),
        fmt_opt(cfg.budgets.daily_usd),
        fmt_opt(cfg.budgets.weekly_usd),
        fmt_opt(cfg.budgets.monthly_usd),
        cfg.budgets.warn_pct,
        cfg.budgets.hard_stop,
        cfg.hooks.show_turn_footer
    );
    0
}

fn cmd_mission(args: &[String]) -> i32 {
    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut clean_args: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--cwd" {
            if let Some(v) = args.get(i + 1) {
                cwd = PathBuf::from(v);
                i += 2;
                continue;
            }
        }
        clean_args.push(args[i].clone());
        i += 1;
    }

    let sub = clean_args.first().map(|s| s.as_str()).unwrap_or("status");
    let rest = if clean_args.len() > 1 {
        &clean_args[1..]
    } else {
        &[]
    };

    match sub {
        "start" => {
            let mut goal_parts = Vec::new();
            let mut verify_cmd: Option<String> = None;
            let mut max_loops: u64 = 25;
            let mut j = 0;
            while j < rest.len() {
                match rest[j].as_str() {
                    "--verify" => {
                        if let Some(v) = rest.get(j + 1) {
                            verify_cmd = Some(v.clone());
                            j += 2;
                            continue;
                        }
                    }
                    "--max-loops" => {
                        if let Some(v) = rest.get(j + 1).and_then(|x| x.parse::<u64>().ok()) {
                            max_loops = v.max(1);
                            j += 2;
                            continue;
                        }
                    }
                    s => goal_parts.push(s.to_string()),
                }
                j += 1;
            }
            let goal = goal_parts.join(" ").trim().to_string();
            if goal.is_empty() {
                eprintln!("error: usage: oh-my-agy mission start \"<goal>\" [--verify \"<cmd>\"] [--max-loops 25]");
                return 2;
            }
            let path = Mission::file_path_for_start(&cwd);
            let m = Mission {
                goal: goal.clone(),
                verify_cmd: verify_cmd.clone(),
                status: "active".into(),
                max_loops,
                loops_used: 0,
                checkpoints: Vec::new(),
                summary: String::new(),
                created_ts: unix_secs_now(),
                updated_ts: unix_secs_now(),
            };
            if let Err(e) = m.save_to(&path) {
                eprintln!("error: {}", e);
                return 1;
            }
            println!("🎯 Long-horizon mission STARTED at {}", path.display());
            println!("  Goal       : {}", goal);
            println!(
                "  Verify Gate: {}",
                verify_cmd.as_deref().unwrap_or("(none)")
            );
            println!("  Max Loops  : {}", max_loops);
            0
        }
        "checkpoint" | "cp" => {
            let note = rest.join(" ").trim().to_string();
            if note.is_empty() {
                eprintln!("error: usage: oh-my-agy mission checkpoint \"<milestone>\"");
                return 2;
            }
            let Some((path, mut m)) = Mission::find_for_cwd(&cwd) else {
                eprintln!("error: no mission found in {}", cwd.display());
                return 1;
            };
            m.add_checkpoint(&note);
            if let Err(e) = m.save_to(&path) {
                eprintln!("error: {}", e);
                return 1;
            }
            println!(
                "✓ Checkpoint #{} recorded (Loop {}/{}): {}",
                m.checkpoints.len(),
                m.loops_used,
                m.max_loops,
                note
            );
            0
        }
        "done" | "complete" => {
            let summary = rest.join(" ").trim().to_string();
            let Some((path, mut m)) = Mission::find_for_cwd(&cwd) else {
                eprintln!("error: no mission found in {}", cwd.display());
                return 1;
            };
            if let Some(cmd) = &m.verify_cmd {
                let verify_dir = path
                    .parent()
                    .and_then(|p| p.parent())
                    .unwrap_or(&cwd);
                match run_verify_command(verify_dir, cmd) {
                    Ok(_) => {
                        println!("✓ Verification gate passed: `{}`", cmd);
                    }
                    Err(err_msg) => {
                        eprintln!("✗ {}", err_msg);
                        eprintln!("Mission remains ACTIVE. Fix failures and re-run `oh-my-agy mission done`.");
                        return 1;
                    }
                }
            }
            m.status = "completed".to_string();
            if !summary.is_empty() {
                m.summary = summary;
            }
            m.updated_ts = unix_secs_now();
            if let Err(e) = m.save_to(&path) {
                eprintln!("error: {}", e);
                return 1;
            }
            println!(
                "🏁 Mission COMPLETED after {}/{} autonomous loops: {}",
                m.loops_used, m.max_loops, m.goal
            );
            0
        }
        "pause" => {
            let Some((path, mut m)) = Mission::find_for_cwd(&cwd) else {
                println!("No active mission in {}.", cwd.display());
                return 0;
            };
            m.status = "paused".to_string();
            m.updated_ts = unix_secs_now();
            let _ = m.save_to(&path);
            println!("⏸️  Mission paused ({})", path.display());
            0
        }
        "resume" => {
            let Some((path, mut m)) = Mission::find_for_cwd(&cwd) else {
                eprintln!("error: no mission found in {}", cwd.display());
                return 1;
            };
            m.status = "active".to_string();
            if m.loops_used >= m.max_loops {
                m.max_loops = m.loops_used + 15;
            }
            m.updated_ts = unix_secs_now();
            let _ = m.save_to(&path);
            println!(
                "▶️  Mission resumed (Loop {}/{})",
                m.loops_used, m.max_loops
            );
            0
        }
        "clear" | "delete" | "reset" => {
            if let Some((path, _)) = Mission::find_for_cwd(&cwd) {
                let _ = std::fs::remove_file(&path);
                println!("✓ Cleared mission file {}", path.display());
            } else {
                println!("No mission file to clear in {}.", cwd.display());
            }
            0
        }
        "status" => {
            let as_json = rest.iter().any(|a| a == "--json");
            let as_md = rest.iter().any(|a| a == "--markdown" || a == "--md");
            let Some((path, m)) = Mission::find_for_cwd(&cwd) else {
                if as_json {
                    println!("null");
                } else {
                    println!("No mission active in {}. Start one with `oh-my-agy mission start \"<goal>\" --verify \"<cmd>\"`.", cwd.display());
                }
                return 0;
            };
            if as_json {
                println!("{}", to_json_pretty(&m.to_json()));
            } else if as_md {
                println!("### 🎯 Active Mission (`{}`)\n", m.status);
                println!("- **Goal**: {}", m.goal);
                println!("- **Loops**: `{}/{}`", m.loops_used, m.max_loops);
                if let Some(cmd) = &m.verify_cmd {
                    println!("- **Verification Gate**: `{}`", cmd);
                }
                if !m.checkpoints.is_empty() {
                    println!("- **Checkpoints**:");
                    for cp in &m.checkpoints {
                        println!("  - {}", cp);
                    }
                }
            } else {
                println!("🎯 Mission ({}) — {}", m.status.to_uppercase(), path.display());
                println!("  Goal       : {}", m.goal);
                println!("  Loops      : {}/{}", m.loops_used, m.max_loops);
                println!(
                    "  Verify Gate: {}",
                    m.verify_cmd.as_deref().unwrap_or("(none)")
                );
                if !m.checkpoints.is_empty() {
                    println!("  Checkpoints:");
                    for (idx, cp) in m.checkpoints.iter().enumerate() {
                        println!("    {}. {}", idx + 1, cp);
                    }
                }
            }
            0
        }
        other => {
            eprintln!(
                "error: unknown mission subcommand '{}' (expected start|checkpoint|done|status|pause|resume|clear)",
                other
            );
            2
        }
    }
}

fn cmd_harness(args: &[String]) -> i32 {
    let mut settings_path = installer::default_settings_path();
    let mut action: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--settings-path" => {
                if let Some(v) = args.get(i + 1) {
                    settings_path = PathBuf::from(v);
                    i += 1;
                }
            }
            s if action.is_none() => action = Some(s),
            other => {
                eprintln!("error: unknown harness argument '{}'", other);
                return 2;
            }
        }
        i += 1;
    }

    match action.unwrap_or("status") {
        "on" | "enable" | "true" | "1" => match installer::set_harness(&settings_path, true) {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        "off" | "disable" | "false" | "0" => match installer::set_harness(&settings_path, false) {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        "status" => match installer::inspect_yolo(&settings_path) {
            Ok(ys) => {
                println!(
                    "Full Autonomous Harness: {}",
                    if ys.harness_ready {
                        "ON 🚀"
                    } else if ys.enabled {
                        "YOLO ONLY ⚡ (run `oh-my-agy harness on` to enable send-immediately)"
                    } else {
                        "OFF 🛡️"
                    }
                );
                println!("  agentMode               : {}", ys.agent_mode);
                println!("  toolPermission          : {}", ys.tool_permission);
                println!("  allowNonWorkspaceAccess : {}", ys.allow_non_workspace);
                println!("  artifactReviewPolicy    : {}", ys.artifact_review);
                println!("  enableTerminalSandbox   : {}", ys.sandbox);
                println!("  queuedMessages          : {}", ys.queued_messages);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        other => {
            eprintln!("error: unknown harness action '{}' (expected on|off|status)", other);
            2
        }
    }
}

fn run_agy_status(cwd: &Path, args: &[&str]) -> io::Result<process::ExitStatus> {
    match process::Command::new("agy")
        .current_dir(cwd)
        .args(args)
        .status()
    {
        Ok(st) => Ok(st),
        #[cfg(windows)]
        Err(e) if e.kind() == io::ErrorKind::NotFound => process::Command::new("cmd")
            .current_dir(cwd)
            .arg("/C")
            .arg("agy")
            .args(args)
            .status(),
        Err(e) => Err(e),
    }
}

fn run_agy_output(args: &[&str]) -> io::Result<process::Output> {
    match process::Command::new("agy").args(args).output() {
        Ok(out) => Ok(out),
        #[cfg(windows)]
        Err(e) if e.kind() == io::ErrorKind::NotFound => process::Command::new("cmd")
            .arg("/C")
            .arg("agy")
            .args(args)
            .output(),
        Err(e) => Err(e),
    }
}

fn cmd_run(args: &[String]) -> i32 {
    let mut cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut verify_cmd: Option<String> = None;
    let mut max_loops: u64 = 25;
    let mut effort: Option<String> = None;
    let mut headless = false;
    let mut goal_parts = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cwd" => {
                if let Some(v) = args.get(i + 1) {
                    cwd = PathBuf::from(v);
                    i += 2;
                    continue;
                }
            }
            "--verify" => {
                if let Some(v) = args.get(i + 1) {
                    verify_cmd = Some(v.clone());
                    i += 2;
                    continue;
                }
            }
            "--max-loops" => {
                if let Some(v) = args.get(i + 1).and_then(|x| x.parse::<u64>().ok()) {
                    max_loops = v.max(1);
                    i += 2;
                    continue;
                }
            }
            "--effort" => {
                if let Some(v) = args.get(i + 1) {
                    effort = Some(v.clone());
                    i += 2;
                    continue;
                }
            }
            "--headless" | "-p" => headless = true,
            s => goal_parts.push(s.to_string()),
        }
        i += 1;
    }

    let goal = goal_parts.join(" ").trim().to_string();
    if goal.is_empty() {
        eprintln!("error: usage: oh-my-agy run \"<goal>\" [--verify \"<cmd>\"] [--max-loops 25] [--effort high] [--headless]");
        return 2;
    }

    let mpath = Mission::file_path_for_start(&cwd);
    let m = Mission {
        goal: goal.clone(),
        verify_cmd: verify_cmd.clone(),
        status: "active".into(),
        max_loops,
        loops_used: 0,
        checkpoints: Vec::new(),
        summary: String::new(),
        created_ts: unix_secs_now(),
        updated_ts: unix_secs_now(),
    };
    if let Err(e) = m.save_to(&mpath) {
        eprintln!("error: {}", e);
        return 1;
    }

    let mut agy_args: Vec<&str> = vec!["--dangerously-skip-permissions", "--mode", "auto"];
    if let Some(eff) = &effort {
        agy_args.push("--effort");
        agy_args.push(eff.as_str());
    }
    let prompt = format!(
        "/long-horizon Execute this autonomous long-horizon mission end-to-end without stopping until verified:\n\nGoal: {}\nVerification Gate: {}\nMax Loops: {}",
        goal,
        verify_cmd.as_deref().unwrap_or("(all tests & build checks)"),
        max_loops
    );
    if headless {
        agy_args.push("-p");
        agy_args.push(&prompt);
    } else {
        agy_args.push("-i");
        agy_args.push(&prompt);
    }

    match run_agy_status(&cwd, &agy_args) {
        Ok(st) => st.code().unwrap_or(0),
        Err(e) => {
            eprintln!("error: failed to launch `agy`: {}", e);
            1
        }
    }
}

fn cmd_usage(data_dir: &Path, args: &[String]) -> i32 {
    let mut cached_only = false;
    let mut format = ReportFormat::Terminal;
    for a in args {
        match a.as_str() {
            "--cached" => cached_only = true,
            "--markdown" | "--md" => format = ReportFormat::Markdown,
            "--json" => format = ReportFormat::Json,
            other => {
                eprintln!("error: unknown usage flag '{}'", other);
                return 2;
            }
        }
    }

    let mut ledger = Ledger::load(data_dir);
    if !cached_only {
        if let Ok(output) = run_agy_output(&["-p", "/usage", "--output-format", "json"]) {
            if output.status.success() {
                if let Ok(stdout) = String::from_utf8(output.stdout) {
                    if let Ok(quotas) = parse_agy_usage_output(&stdout) {
                        if ledger.update_quotas(quotas) {
                            let _ = ledger.save(data_dir);
                        }
                    }
                }
            }
        }
    }

    println!(
        "{}",
        render_usage_quotas(&ledger.quotas, ledger.quotas_updated_ts, format)
    );
    0
}

fn cmd_yolo(args: &[String]) -> i32 {
    let mut settings_path = installer::default_settings_path();
    let mut action: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--settings-path" => {
                if let Some(v) = args.get(i + 1) {
                    settings_path = PathBuf::from(v);
                    i += 1;
                }
            }
            s if action.is_none() => action = Some(s),
            other => {
                eprintln!("error: unknown yolo argument '{}'", other);
                return 2;
            }
        }
        i += 1;
    }

    match action.unwrap_or("status") {
        "on" | "enable" | "true" | "1" => match installer::set_yolo(&settings_path, true) {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        "off" | "disable" | "false" | "0" => match installer::set_yolo(&settings_path, false) {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        "status" => match installer::inspect_yolo(&settings_path) {
            Ok(ys) => {
                println!(
                    "Full YOLO Mode: {}",
                    if ys.enabled { "ON ⚡" } else { "OFF 🛡️" }
                );
                println!("  agentMode               : {}", ys.agent_mode);
                println!("  toolPermission          : {}", ys.tool_permission);
                println!("  allowNonWorkspaceAccess : {}", ys.allow_non_workspace);
                println!("  artifactReviewPolicy    : {}", ys.artifact_review);
                println!("  enableTerminalSandbox   : {}", ys.sandbox);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        other => {
            eprintln!("error: unknown yolo action '{}' (expected on|off|status)", other);
            2
        }
    }
}

fn cmd_install(data_dir: &Path, args: &[String]) -> i32 {
    let mut settings_path = installer::default_settings_path();
    let mut bin_dir = installer::default_bin_dir();
    let mut enable_yolo = false;
    let mut run_sync = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--yolo" | "--harness" => enable_yolo = true,
            "--no-sync" => run_sync = false,
            "--settings-path" => {
                if let Some(v) = args.get(i + 1) {
                    settings_path = PathBuf::from(v);
                    i += 1;
                }
            }
            "--bin-dir" => {
                if let Some(v) = args.get(i + 1) {
                    bin_dir = PathBuf::from(v);
                    i += 1;
                }
            }
            other => {
                eprintln!("error: unknown install flag '{}'", other);
                return 2;
            }
        }
        i += 1;
    }
    match installer::install(data_dir, &settings_path, &bin_dir, enable_yolo) {
        Ok(msg) => {
            println!("{}", msg);
            if run_sync {
                match bridge::sync_harness(&config::home_dir(), false) {
                    Ok(rep) => println!("{}", rep.format_summary()),
                    Err(e) => eprintln!("warning: harness bridge sync failed: {}", e),
                }
            }
            0
        }
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    }
}

fn cmd_sync(args: &[String]) -> i32 {
    let mut lean = false;
    let mut all = false;
    let mut quiet = false;
    let mut home = config::home_dir();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lean" => lean = true,
            "--all" => all = true,
            "--quiet" | "-q" => quiet = true,
            "--home" => {
                if let Some(v) = args.get(i + 1) {
                    home = PathBuf::from(v);
                    i += 1;
                }
            }
            other => {
                eprintln!("error: unknown sync flag '{}'", other);
                return 2;
            }
        }
        i += 1;
    }
    match bridge::sync_harness_with_mode(&home, lean, all) {
        Ok(rep) => {
            if !quiet {
                println!("{}", rep.format_summary());
            }
            0
        }
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    }
}

fn cmd_uninstall(args: &[String]) -> i32 {
    let mut settings_path = installer::default_settings_path();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--settings-path" {
            if let Some(v) = args.get(i + 1) {
                settings_path = PathBuf::from(v);
                i += 1;
            }
        }
        i += 1;
    }
    match installer::uninstall(&settings_path) {
        Ok(msg) => {
            println!("{}", msg);
            0
        }
        Err(e) => {
            eprintln!("error: {}", e);
            1
        }
    }
}

fn cmd_doctor(data_dir: &Path, args: &[String]) -> i32 {
    let mut settings_path = installer::default_settings_path();
    let mut bin_dir = installer::default_bin_dir();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--settings-path" => {
                if let Some(v) = args.get(i + 1) {
                    settings_path = PathBuf::from(v);
                    i += 1;
                }
            }
            "--bin-dir" => {
                if let Some(v) = args.get(i + 1) {
                    bin_dir = PathBuf::from(v);
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    println!("{}", installer::doctor(data_dir, &settings_path, &bin_dir));
    0
}

#[allow(dead_code)]
fn _keep_json_value(_: JsonValue) {}
