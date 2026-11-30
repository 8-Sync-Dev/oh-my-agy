mod config;
mod hooks;
mod installer;
mod json;
mod ledger;
mod payload;
mod report;
mod statusline;
mod time_util;
mod title;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process;

use config::{resolve_data_dir, OhMyAgyConfig, Theme};
use json::{parse_json, JsonValue};
use ledger::Ledger;
use payload::{parse_agy_usage_output, HookPayload, StatusPayload, TranscriptStats};
use report::{
    render_report, render_transcript_report, render_usage_quotas, ReportFormat, ReportPeriod,
};
use statusline::{format_usd, render_preview, render_statusline};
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
  statusline                 Read agy statusLine JSON on stdin and render ANSI HUD (with 5h + weekly quota)
  title                      Read agy title JSON on stdin and render window title
  hook [event]               Handle agy lifecycle hooks (SessionStart|PreInvocation|PostInvocation|Stop)
  usage [options]            Show live 5-Hour & Weekly quota pools matching `/usage` (alias: `quota`)
                             Options: --cached, --markdown, --json
  yolo [on|off|status]       Enable/disable Full YOLO mode in agy settings.json (always-proceed + non-workspace)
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
                             Options: --yolo --settings-path <file> --bin-dir <dir>
  uninstall [--settings-path <file>]
                             Remove oh-my-agy statusLine/title entries from settings.json
  doctor [options]           Check installation, settings.json, config, and ledger health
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
        "uninstall" => cmd_uninstall(rest),
        "doctor" => cmd_doctor(&data_dir, rest),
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
        if let Ok(output) = process::Command::new("agy")
            .args(["-p", "/usage", "--output-format", "json"])
            .output()
        {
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
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--yolo" => enable_yolo = true,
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
