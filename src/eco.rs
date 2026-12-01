use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use crate::clean::{
    cleanup_scratch_older_than_report, default_cache_dir, default_scratch_dir, format_age,
    format_bytes, inspect_scratch_dir, inspect_trash_dir, purge_trash_with_options, ScratchStats,
    TrashStats,
};
use crate::config::{home_dir, resolve_data_dir};
use crate::json::{to_json_pretty, JsonValue};
use crate::ls::{collect_snapshot, default_agy_sessions_dirs, LsOptions, SessionCounts};
use crate::time_util::{inspect_stamp, unix_secs_now, StampStatus};

pub const PROACTIVE_SCAN_COOLDOWN_SECS: u64 = 600;
pub const PROACTIVE_STOP_COOLDOWN_SECS: u64 = 60;
pub const AUTO_COMPACT_COOLDOWN_SECS: u64 = 21_600;
pub const AUTO_COMPACT_DB_COUNT_THRESHOLD: usize = 300;
pub const AUTO_COMPACT_BYTES_THRESHOLD: u64 = 1_610_612_736; // 1.5 GiB
pub const AUTO_COMPACT_PRECOMPACT_GUARD_BYTES: u64 = 1_610_612_736; // 1.5 GiB
pub const WSL_DROP_CACHES_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2.0 GiB
const SCRATCH_AGE_SECS: u64 = 12 * 3600;
const TRASH_AGE_SECS: u64 = 7 * 86_400;
const SEVEN_DAYS_SECS: u64 = 7 * 86_400;
const FOURTEEN_DAYS_SECS: u64 = 14 * 86_400;
const ONE_DAY_SECS: u64 = 86_400;

#[derive(Debug, Clone)]
pub struct DbFileInfo {
    pub name: String,
    pub size_bytes: u64,
    pub age_secs: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ConversationsStats {
    pub exists: bool,
    pub db_count: usize,
    pub db_bytes: u64,
    pub sidecar_count: usize,
    pub sidecar_bytes: u64,
    pub legacy_bak_count: usize,
    pub legacy_bak_bytes: u64,
    pub total_bytes: u64,
    pub older_7d_count: usize,
    pub older_7d_bytes: u64,
    pub older_14d_count: usize,
    pub older_14d_bytes: u64,
    pub top_dbs: Vec<DbFileInfo>,
    pub precompact_exists: bool,
    pub precompact_db_count: usize,
    pub precompact_file_count: usize,
    pub precompact_bytes: u64,
    pub precompact_older_24h_count: usize,
    pub precompact_older_24h_bytes: u64,
}

impl ConversationsStats {
    pub fn backup_file_count(&self) -> usize {
        self.precompact_file_count + self.legacy_bak_count
    }

    pub fn backup_bytes(&self) -> u64 {
        self.precompact_bytes + self.legacy_bak_bytes
    }
}

#[derive(Debug, Clone, Default)]
pub struct SystemProbe {
    pub is_windows: bool,
    pub vmmem_running: bool,
    pub vmmem_process_name: String,
    pub vmmem_working_set_bytes: u64,
    pub docker_available: bool,
    pub docker_check_ok: bool,
    pub docker_containers: Vec<String>,
    pub docker_error: String,
}

#[derive(Debug, Clone)]
pub struct EcoEnv {
    pub gemini_dir: PathBuf,
    pub cli_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub scratch_dir: PathBuf,
    pub agy_sessions_dirs: Vec<PathBuf>,
    pub include_live_ls: bool,
    pub include_omp: bool,
}

impl Default for EcoEnv {
    fn default() -> Self {
        let home = home_dir();
        let gemini_dir = home.join(".gemini");
        let cli_dir = gemini_dir.join("antigravity-cli");
        Self {
            gemini_dir,
            cli_dir,
            data_dir: resolve_data_dir(None),
            cache_dir: default_cache_dir(),
            scratch_dir: default_scratch_dir(),
            agy_sessions_dirs: default_agy_sessions_dirs(&home),
            include_live_ls: true,
            include_omp: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EcoDiagnostic {
    pub conversations: ConversationsStats,
    pub sessions: SessionCounts,
    pub system: SystemProbe,
    pub proactive_scan_stamp: StampStatus,
    pub proactive_stop_stamp: StampStatus,
    pub auto_compact_stamp: StampStatus,
    pub scratch: ScratchStats,
    pub trash: TrashStats,
    pub recommendations: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CmdRunOutcome {
    pub success: bool,
    pub benign_lock_warning: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct EcoApplyOutcome {
    pub delete_backups_requested: bool,
    pub before_conv_bytes: u64,
    pub after_conv_bytes: u64,
    pub before_backup_bytes: u64,
    pub after_backup_bytes: u64,
    pub conv_saved_bytes: u64,
    pub backup_saved_bytes: u64,
    pub compact_benign_lock_skipped: bool,
    pub compact_status: String,
    pub delete_backups_status: String,
    pub wsl_drop_caches_status: String,
    pub vmmem_before_bytes: u64,
    pub vmmem_after_bytes: u64,
    pub trash_purged_count: usize,
    pub trash_purged_bytes: u64,
    pub scratch_pruned_count: usize,
    pub scratch_pruned_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct EcoReport {
    pub apply: Option<EcoApplyOutcome>,
    pub diagnostic: EcoDiagnostic,
}

pub trait EcoRunner {
    fn run_agy_compact(&self, delete_backups: bool) -> CmdRunOutcome;
    fn probe_system(&self) -> SystemProbe;
    fn run_wsl_drop_caches(&self) -> CmdRunOutcome;
}

pub struct RealEcoRunner;

impl EcoRunner for RealEcoRunner {
    fn run_agy_compact(&self, delete_backups: bool) -> CmdRunOutcome {
        let args: &[&str] = if delete_backups {
            &["conversations", "compact", "--yes", "--delete-backups"]
        } else {
            &["conversations", "compact", "--yes"]
        };
        let output = match Command::new("agy").args(args).output() {
            Ok(out) => Ok(out),
            #[cfg(windows)]
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Command::new("cmd").arg("/C").arg("agy").args(args).output()
            }
            Err(e) => Err(e),
        };
        match output {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{}\n{}", stdout.trim(), stderr.trim()).trim().to_string();
                let benign = is_benign_compact_lock_output(&combined);
                if out.status.success() {
                    CmdRunOutcome {
                        success: true,
                        benign_lock_warning: false,
                        summary: first_meaningful_line(&combined)
                            .unwrap_or_else(|| "ok".to_string()),
                    }
                } else if benign {
                    CmdRunOutcome {
                        success: true,
                        benign_lock_warning: true,
                        summary: "completed with active open-db rename skips (benign)".to_string(),
                    }
                } else {
                    CmdRunOutcome {
                        success: false,
                        benign_lock_warning: false,
                        summary: first_meaningful_line(&combined).unwrap_or_else(|| {
                            format!("exit {}", out.status.code().unwrap_or(1))
                        }),
                    }
                }
            }
            Err(e) => CmdRunOutcome {
                success: false,
                benign_lock_warning: false,
                summary: format!("failed to run `agy`: {}", e),
            },
        }
    }

    fn probe_system(&self) -> SystemProbe {
        probe_system_native()
    }

    fn run_wsl_drop_caches(&self) -> CmdRunOutcome {
        #[cfg(windows)]
        {
            match Command::new("wsl")
                .args(["-u", "root", "--", "sh", "-c", "sync; echo 3 > /proc/sys/vm/drop_caches"])
                .output()
            {
                Ok(out) if out.status.success() => CmdRunOutcome {
                    success: true,
                    benign_lock_warning: false,
                    summary: "dropped WSL2 pagecache".to_string(),
                },
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    CmdRunOutcome {
                        success: false,
                        benign_lock_warning: false,
                        summary: if err.is_empty() {
                            format!("wsl exited {}", out.status.code().unwrap_or(1))
                        } else {
                            err
                        },
                    }
                }
                Err(e) => CmdRunOutcome {
                    success: false,
                    benign_lock_warning: false,
                    summary: format!("wsl exec failed: {}", e),
                },
            }
        }
        #[cfg(not(windows))]
        {
            CmdRunOutcome {
                success: false,
                benign_lock_warning: false,
                summary: "non-windows host".to_string(),
            }
        }
    }
}

pub fn is_benign_compact_lock_output(combined: &str) -> bool {
    let lower = combined.to_lowercase();
    lower.contains("being used by another process")
        || lower.contains("cannot access the file")
        || lower.contains("os error 32")
        || lower.contains("text file busy")
        || lower.contains("compacted")
}

fn first_meaningful_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(120).collect())
}

pub fn scan_conversations(cli_dir: &Path, now_secs: i64) -> ConversationsStats {
    let mut stats = ConversationsStats::default();
    let conv_dir = cli_dir.join("conversations");
    let mut dbs: Vec<DbFileInfo> = Vec::new();

    if let Ok(rd) = fs::read_dir(&conv_dir) {
        stats.exists = true;
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !md.is_file() {
                continue;
            }
            let size = md.len();
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            let mtime_secs = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(now_secs);
            let age_secs = now_secs.saturating_sub(mtime_secs).max(0) as u64;

            if lower.ends_with(".db") {
                stats.db_count += 1;
                stats.db_bytes = stats.db_bytes.saturating_add(size);
                if age_secs >= SEVEN_DAYS_SECS {
                    stats.older_7d_count += 1;
                    stats.older_7d_bytes = stats.older_7d_bytes.saturating_add(size);
                }
                if age_secs >= FOURTEEN_DAYS_SECS {
                    stats.older_14d_count += 1;
                    stats.older_14d_bytes = stats.older_14d_bytes.saturating_add(size);
                }
                dbs.push(DbFileInfo {
                    name,
                    size_bytes: size,
                    age_secs,
                });
            } else if lower.contains(".bak") {
                stats.legacy_bak_count += 1;
                stats.legacy_bak_bytes = stats.legacy_bak_bytes.saturating_add(size);
            } else {
                stats.sidecar_count += 1;
                stats.sidecar_bytes = stats.sidecar_bytes.saturating_add(size);
            }
        }
    }

    dbs.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.name.cmp(&b.name))
    });
    dbs.truncate(5);
    stats.top_dbs = dbs;
    stats.total_bytes = stats
        .db_bytes
        .saturating_add(stats.sidecar_bytes)
        .saturating_add(stats.legacy_bak_bytes);

    let pre_dir = cli_dir.join("conversations_precompact");
    if let Ok(rd) = fs::read_dir(&pre_dir) {
        stats.precompact_exists = true;
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !md.is_file() {
                continue;
            }
            let size = md.len();
            let lower = entry.file_name().to_string_lossy().to_lowercase();
            stats.precompact_file_count += 1;
            stats.precompact_bytes = stats.precompact_bytes.saturating_add(size);
            if lower.ends_with(".db") {
                stats.precompact_db_count += 1;
            }
            let mtime_secs = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(now_secs);
            let age_secs = now_secs.saturating_sub(mtime_secs).max(0) as u64;
            if age_secs >= ONE_DAY_SECS {
                stats.precompact_older_24h_count += 1;
                stats.precompact_older_24h_bytes =
                    stats.precompact_older_24h_bytes.saturating_add(size);
            }
        }
    }

    stats
}

pub fn should_auto_compact(stats: &ConversationsStats) -> bool {
    let bloated = stats.db_count > AUTO_COMPACT_DB_COUNT_THRESHOLD
        || stats.db_bytes > AUTO_COMPACT_BYTES_THRESHOLD;
    let precompact_heavy = stats.precompact_bytes >= AUTO_COMPACT_PRECOMPACT_GUARD_BYTES
        || (stats.precompact_bytes > 0
            && stats.precompact_bytes.saturating_mul(2) >= stats.db_bytes);
    bloated && !precompact_heavy
}

#[cfg(any(windows, test))]
fn parse_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                fields.push(cur.clone());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    fields.push(cur);
    fields
}

#[cfg(any(windows, test))]
pub fn parse_tasklist_mem_bytes(csv: &str) -> Option<(String, u64)> {
    let mut matched_name: Option<String> = None;
    let mut total_bytes: u64 = 0;
    for line in csv.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("INFO:") {
            continue;
        }
        let cols = parse_csv_row(trimmed);
        if cols.len() < 5 {
            continue;
        }
        let proc_name = cols[0].trim();
        if !proc_name.to_lowercase().contains("vmmem") {
            continue;
        }
        let digits: String = cols[4].chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(kb) = digits.parse::<u64>() {
            if matched_name.is_none() {
                matched_name = Some(proc_name.to_string());
            }
            total_bytes = total_bytes.saturating_add(kb.saturating_mul(1024));
        }
    }
    matched_name.map(|name| (name, total_bytes))
}

pub fn parse_docker_ps_q(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

pub fn probe_system_native() -> SystemProbe {
    let mut probe = SystemProbe {
        is_windows: cfg!(windows),
        ..Default::default()
    };

    #[cfg(windows)]
    {
        for target in ["vmmemWSL", "vmmem.exe", "vmmem"] {
            let filter = format!("IMAGENAME eq {}", target);
            if let Ok(out) = Command::new("tasklist")
                .args(["/FI", &filter, "/FO", "CSV", "/NH"])
                .output()
            {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    if let Some((pname, bytes)) = parse_tasklist_mem_bytes(&text) {
                        probe.vmmem_running = true;
                        probe.vmmem_process_name = pname;
                        probe.vmmem_working_set_bytes = bytes;
                        break;
                    }
                }
            }
        }
    }

    match Command::new("docker").args(["ps", "-q"]).output() {
        Ok(out) => {
            probe.docker_available = true;
            if out.status.success() {
                probe.docker_check_ok = true;
                probe.docker_containers = parse_docker_ps_q(&String::from_utf8_lossy(&out.stdout));
            } else {
                probe.docker_check_ok = false;
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                probe.docker_error = if err.is_empty() {
                    format!("exit {}", out.status.code().unwrap_or(1))
                } else {
                    err
                };
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            probe.docker_available = false;
            probe.docker_check_ok = true;
        }
        Err(e) => {
            probe.docker_available = true;
            probe.docker_check_ok = false;
            probe.docker_error = e.to_string();
        }
    }

    probe
}

pub fn collect_diagnostic(env: &EcoEnv, system: SystemProbe) -> EcoDiagnostic {
    let now_secs = unix_secs_now();
    let conversations = scan_conversations(&env.cli_dir, now_secs);

    let ls_opts = LsOptions {
        show_all: true,
        filter_dir: env.cli_dir.clone(),
        as_json: false,
        gemini_dir: env.gemini_dir.clone(),
        data_dir: env.data_dir.clone(),
        agy_sessions_dirs: env.agy_sessions_dirs.clone(),
        include_live_ls: env.include_live_ls,
        include_omp: env.include_omp,
    };
    let sessions = collect_snapshot(&ls_opts).counts();

    let proactive_scan_stamp = inspect_stamp(
        &env.cache_dir.join("proactive-scan.stamp"),
        now_secs,
        PROACTIVE_SCAN_COOLDOWN_SECS,
    );
    let proactive_stop_stamp = inspect_stamp(
        &env.cache_dir.join("proactive-stop.stamp"),
        now_secs,
        PROACTIVE_STOP_COOLDOWN_SECS,
    );
    let auto_compact_stamp = inspect_stamp(
        &env.cache_dir.join("auto-compact.stamp"),
        now_secs,
        AUTO_COMPACT_COOLDOWN_SECS,
    );
    let scratch = inspect_scratch_dir(&env.scratch_dir, SCRATCH_AGE_SECS);
    let trash = inspect_trash_dir(&env.cache_dir, TRASH_AGE_SECS);

    let mut recommendations = Vec::new();
    if conversations.db_count > AUTO_COMPACT_DB_COUNT_THRESHOLD
        || conversations.db_bytes > AUTO_COMPACT_BYTES_THRESHOLD
    {
        recommendations.push("Run `oh-my-agy eco --apply` to compact idle conversation DBs.".to_string());
    }
    if conversations.precompact_bytes > 0 {
        recommendations.push(format!(
            "Reclaim {} in `conversations_precompact/` via `oh-my-agy eco --apply --delete-backups`.",
            format_bytes(conversations.precompact_bytes)
        ));
    }
    if conversations.older_14d_count > 0 {
        recommendations.push(format!(
            "Preview pruning {} DB(s) older than 14d ({}) via `agy conversations clean --dry-run --older-than 14d`.",
            conversations.older_14d_count,
            format_bytes(conversations.older_14d_bytes)
        ));
    }
    if system.vmmem_running
        && system.vmmem_working_set_bytes > WSL_DROP_CACHES_THRESHOLD_BYTES
        && system.docker_containers.is_empty()
        && system.docker_check_ok
    {
        recommendations.push(
            "WSL2 `vmmemWSL` > 2 GiB with 0 Docker containers: `oh-my-agy eco --apply` can drop Linux pagecache."
                .to_string(),
        );
    }
    if scratch.older_subdirs > 0 || trash.older_folders > 0 {
        recommendations.push(
            "Run `oh-my-agy eco --apply` to purge >7d trash and >12h scratch directories."
                .to_string(),
        );
    }

    EcoDiagnostic {
        conversations,
        sessions,
        system,
        proactive_scan_stamp,
        proactive_stop_stamp,
        auto_compact_stamp,
        scratch,
        trash,
        recommendations,
    }
}

pub fn run_eco_with_runner(
    env: &EcoEnv,
    apply: bool,
    delete_backups: bool,
    runner: &dyn EcoRunner,
) -> EcoReport {
    if !apply {
        let sys = runner.probe_system();
        let diagnostic = collect_diagnostic(env, sys);
        return EcoReport {
            apply: None,
            diagnostic,
        };
    }

    let now_secs = unix_secs_now();
    let before_conv = scan_conversations(&env.cli_dir, now_secs);
    let mut out = EcoApplyOutcome {
        delete_backups_requested: delete_backups,
        before_conv_bytes: before_conv.total_bytes,
        before_backup_bytes: before_conv.backup_bytes(),
        ..Default::default()
    };

    // Step A: Lossless conversation compaction (+ optional --delete-backups)
    let compact_res = runner.run_agy_compact(false);
    out.compact_benign_lock_skipped = compact_res.benign_lock_warning;
    out.compact_status = if compact_res.success {
        compact_res.summary
    } else {
        format!("error: {}", compact_res.summary)
    };

    if delete_backups {
        let del_res = runner.run_agy_compact(true);
        out.delete_backups_status = if del_res.success {
            del_res.summary
        } else {
            format!("error: {}", del_res.summary)
        };
    } else {
        out.delete_backups_status = "skipped (--delete-backups not passed)".to_string();
    }

    let after_conv = scan_conversations(&env.cli_dir, unix_secs_now());
    out.after_conv_bytes = after_conv.total_bytes;
    out.after_backup_bytes = after_conv.backup_bytes();
    out.conv_saved_bytes = out.before_conv_bytes.saturating_sub(out.after_conv_bytes);
    out.backup_saved_bytes = out
        .before_backup_bytes
        .saturating_sub(out.after_backup_bytes);

    // Step B: WSL2 pagecache drop ONLY when Windows + docker ps -q completely empty + vmmemWSL > 2 GiB
    let sys_before = runner.probe_system();
    out.vmmem_before_bytes = sys_before.vmmem_working_set_bytes;
    out.vmmem_after_bytes = sys_before.vmmem_working_set_bytes;

    if !sys_before.is_windows {
        out.wsl_drop_caches_status = "skipped: non-windows host".to_string();
    } else if !sys_before.docker_check_ok {
        out.wsl_drop_caches_status = format!(
            "skipped: docker check failed ({})",
            sys_before.docker_error
        );
    } else if !sys_before.docker_containers.is_empty() {
        out.wsl_drop_caches_status = format!(
            "skipped: docker container(s) active ({} running)",
            sys_before.docker_containers.len()
        );
    } else if !sys_before.vmmem_running
        || sys_before.vmmem_working_set_bytes <= WSL_DROP_CACHES_THRESHOLD_BYTES
    {
        out.wsl_drop_caches_status = format!(
            "skipped: vmmemWSL {} <= 2.00 GiB",
            format_bytes(sys_before.vmmem_working_set_bytes)
        );
    } else {
        let drop_res = runner.run_wsl_drop_caches();
        let sys_after = runner.probe_system();
        out.vmmem_after_bytes = sys_after.vmmem_working_set_bytes;
        out.wsl_drop_caches_status = if drop_res.success {
            let saved = out.vmmem_before_bytes.saturating_sub(out.vmmem_after_bytes);
            format!(
                "executed: {} -> {} (freed {})",
                format_bytes(out.vmmem_before_bytes),
                format_bytes(out.vmmem_after_bytes),
                format_bytes(saved)
            )
        } else {
            format!("error: {}", drop_res.summary)
        };
    }

    // Step C: Purge trash (>7d) and prune scratch (>12h)
    if let Ok(purged) = purge_trash_with_options(&env.cache_dir, TRASH_AGE_SECS) {
        out.trash_purged_count = purged.purged_count;
        out.trash_purged_bytes = purged.purged_bytes;
    }
    let scratch_pruned = cleanup_scratch_older_than_report(&env.scratch_dir, SCRATCH_AGE_SECS);
    out.scratch_pruned_count = scratch_pruned.removed_count;
    out.scratch_pruned_bytes = scratch_pruned.removed_bytes;

    let final_sys = runner.probe_system();
    let diagnostic = collect_diagnostic(env, final_sys);
    EcoReport {
        apply: Some(out),
        diagnostic,
    }
}

fn stamp_to_json(st: &StampStatus) -> JsonValue {
    let mut m = BTreeMap::new();
    m.insert("path".into(), JsonValue::String(st.path.display().to_string()));
    m.insert("exists".into(), JsonValue::Bool(st.exists));
    match st.timestamp_secs {
        Some(ts) => m.insert("timestamp_secs".into(), JsonValue::Number(ts as f64)),
        None => m.insert("timestamp_secs".into(), JsonValue::Null),
    };
    match st.age_secs {
        Some(age) => m.insert("age_secs".into(), JsonValue::Number(age as f64)),
        None => m.insert("age_secs".into(), JsonValue::Null),
    };
    m.insert(
        "cooldown_secs".into(),
        JsonValue::Number(st.cooldown_secs as f64),
    );
    m.insert(
        "cooldown_active".into(),
        JsonValue::Bool(st.cooldown_active),
    );
    JsonValue::Object(m)
}

pub fn render_eco_report(rep: &EcoReport, as_json: bool) -> String {
    let d = &rep.diagnostic;
    let c = &d.conversations;

    if as_json {
        let mut root = BTreeMap::new();
        root.insert(
            "mode".into(),
            JsonValue::String(if rep.apply.is_some() {
                "apply".to_string()
            } else {
                "diagnostic".to_string()
            }),
        );

        let mut conv = BTreeMap::new();
        conv.insert("exists".into(), JsonValue::Bool(c.exists));
        conv.insert("db_count".into(), JsonValue::Number(c.db_count as f64));
        conv.insert("db_bytes".into(), JsonValue::Number(c.db_bytes as f64));
        conv.insert("sidecar_count".into(), JsonValue::Number(c.sidecar_count as f64));
        conv.insert("sidecar_bytes".into(), JsonValue::Number(c.sidecar_bytes as f64));
        conv.insert("total_bytes".into(), JsonValue::Number(c.total_bytes as f64));
        conv.insert("older_7d_count".into(), JsonValue::Number(c.older_7d_count as f64));
        conv.insert("older_7d_bytes".into(), JsonValue::Number(c.older_7d_bytes as f64));
        conv.insert("older_14d_count".into(), JsonValue::Number(c.older_14d_count as f64));
        conv.insert("older_14d_bytes".into(), JsonValue::Number(c.older_14d_bytes as f64));
        conv.insert("backup_file_count".into(), JsonValue::Number(c.backup_file_count() as f64));
        conv.insert("backup_bytes".into(), JsonValue::Number(c.backup_bytes() as f64));
        conv.insert("precompact_exists".into(), JsonValue::Bool(c.precompact_exists));
        conv.insert("precompact_db_count".into(), JsonValue::Number(c.precompact_db_count as f64));
        conv.insert("precompact_file_count".into(), JsonValue::Number(c.precompact_file_count as f64));
        conv.insert("precompact_bytes".into(), JsonValue::Number(c.precompact_bytes as f64));
        conv.insert("precompact_older_24h_count".into(), JsonValue::Number(c.precompact_older_24h_count as f64));
        conv.insert("precompact_older_24h_bytes".into(), JsonValue::Number(c.precompact_older_24h_bytes as f64));
        conv.insert(
            "top_dbs".into(),
            JsonValue::Array(
                c.top_dbs
                    .iter()
                    .map(|db| {
                        let mut dm = BTreeMap::new();
                        dm.insert("name".into(), JsonValue::String(db.name.clone()));
                        dm.insert("size_bytes".into(), JsonValue::Number(db.size_bytes as f64));
                        dm.insert("age_secs".into(), JsonValue::Number(db.age_secs as f64));
                        JsonValue::Object(dm)
                    })
                    .collect(),
            ),
        );
        root.insert("conversations".into(), JsonValue::Object(conv));

        let mut sess = BTreeMap::new();
        sess.insert("agy_total".into(), JsonValue::Number(d.sessions.agy_total as f64));
        sess.insert("agy_live".into(), JsonValue::Number(d.sessions.agy_live as f64));
        sess.insert("omp_total".into(), JsonValue::Number(d.sessions.omp_total as f64));
        sess.insert("omp_live".into(), JsonValue::Number(d.sessions.omp_live as f64));
        root.insert("sessions".into(), JsonValue::Object(sess));

        let mut sys = BTreeMap::new();
        sys.insert("is_windows".into(), JsonValue::Bool(d.system.is_windows));
        sys.insert("vmmem_running".into(), JsonValue::Bool(d.system.vmmem_running));
        sys.insert(
            "vmmem_process_name".into(),
            JsonValue::String(d.system.vmmem_process_name.clone()),
        );
        sys.insert(
            "vmmem_working_set_bytes".into(),
            JsonValue::Number(d.system.vmmem_working_set_bytes as f64),
        );
        sys.insert(
            "docker_available".into(),
            JsonValue::Bool(d.system.docker_available),
        );
        sys.insert(
            "docker_check_ok".into(),
            JsonValue::Bool(d.system.docker_check_ok),
        );
        sys.insert(
            "docker_running_count".into(),
            JsonValue::Number(d.system.docker_containers.len() as f64),
        );
        sys.insert(
            "docker_container_ids".into(),
            JsonValue::Array(
                d.system
                    .docker_containers
                    .iter()
                    .map(|id| JsonValue::String(id.clone()))
                    .collect(),
            ),
        );
        root.insert("system".into(), JsonValue::Object(sys));

        let mut stamps = BTreeMap::new();
        stamps.insert(
            "proactive_scan".into(),
            stamp_to_json(&d.proactive_scan_stamp),
        );
        stamps.insert(
            "proactive_stop".into(),
            stamp_to_json(&d.proactive_stop_stamp),
        );
        stamps.insert("auto_compact".into(), stamp_to_json(&d.auto_compact_stamp));
        root.insert("stamps".into(), JsonValue::Object(stamps));

        let mut scratch = BTreeMap::new();
        scratch.insert("exists".into(), JsonValue::Bool(d.scratch.exists));
        scratch.insert(
            "total_subdirs".into(),
            JsonValue::Number(d.scratch.total_subdirs as f64),
        );
        scratch.insert(
            "total_bytes".into(),
            JsonValue::Number(d.scratch.total_bytes as f64),
        );
        scratch.insert(
            "older_12h_subdirs".into(),
            JsonValue::Number(d.scratch.older_subdirs as f64),
        );
        scratch.insert(
            "older_12h_bytes".into(),
            JsonValue::Number(d.scratch.older_bytes as f64),
        );
        root.insert("scratch".into(), JsonValue::Object(scratch));

        let mut trash = BTreeMap::new();
        trash.insert("exists".into(), JsonValue::Bool(d.trash.exists));
        trash.insert(
            "total_folders".into(),
            JsonValue::Number(d.trash.total_folders as f64),
        );
        trash.insert(
            "total_bytes".into(),
            JsonValue::Number(d.trash.total_bytes as f64),
        );
        trash.insert(
            "older_7d_folders".into(),
            JsonValue::Number(d.trash.older_folders as f64),
        );
        trash.insert(
            "older_7d_bytes".into(),
            JsonValue::Number(d.trash.older_bytes as f64),
        );
        root.insert("trash".into(), JsonValue::Object(trash));

        if let Some(app) = &rep.apply {
            let mut am = BTreeMap::new();
            am.insert(
                "delete_backups_requested".into(),
                JsonValue::Bool(app.delete_backups_requested),
            );
            am.insert(
                "before_conv_bytes".into(),
                JsonValue::Number(app.before_conv_bytes as f64),
            );
            am.insert(
                "after_conv_bytes".into(),
                JsonValue::Number(app.after_conv_bytes as f64),
            );
            am.insert(
                "before_backup_bytes".into(),
                JsonValue::Number(app.before_backup_bytes as f64),
            );
            am.insert(
                "after_backup_bytes".into(),
                JsonValue::Number(app.after_backup_bytes as f64),
            );
            am.insert(
                "conv_saved_bytes".into(),
                JsonValue::Number(app.conv_saved_bytes as f64),
            );
            am.insert(
                "backup_saved_bytes".into(),
                JsonValue::Number(app.backup_saved_bytes as f64),
            );
            am.insert(
                "compact_benign_lock_skipped".into(),
                JsonValue::Bool(app.compact_benign_lock_skipped),
            );
            am.insert(
                "compact_status".into(),
                JsonValue::String(app.compact_status.clone()),
            );
            am.insert(
                "delete_backups_status".into(),
                JsonValue::String(app.delete_backups_status.clone()),
            );
            am.insert(
                "wsl_drop_caches_status".into(),
                JsonValue::String(app.wsl_drop_caches_status.clone()),
            );
            am.insert(
                "vmmem_before_bytes".into(),
                JsonValue::Number(app.vmmem_before_bytes as f64),
            );
            am.insert(
                "vmmem_after_bytes".into(),
                JsonValue::Number(app.vmmem_after_bytes as f64),
            );
            am.insert(
                "trash_purged_count".into(),
                JsonValue::Number(app.trash_purged_count as f64),
            );
            am.insert(
                "trash_purged_bytes".into(),
                JsonValue::Number(app.trash_purged_bytes as f64),
            );
            am.insert(
                "scratch_pruned_count".into(),
                JsonValue::Number(app.scratch_pruned_count as f64),
            );
            am.insert(
                "scratch_pruned_bytes".into(),
                JsonValue::Number(app.scratch_pruned_bytes as f64),
            );
            root.insert("apply".into(), JsonValue::Object(am));
        }

        return to_json_pretty(&JsonValue::Object(root));
    }

    let mut out = String::new();
    if let Some(app) = &rep.apply {
        out.push_str("## 🌿 oh-my-agy Eco Optimization Applied\n\n");
        out.push_str("| Step | Action | Result |\n| :--- | :--- | :--- |\n");
        out.push_str(&format!(
            "| **A1** | `agy conversations compact --yes` | {} -> {} (saved **{}**) · {} |\n",
            format_bytes(app.before_conv_bytes),
            format_bytes(app.after_conv_bytes),
            format_bytes(app.conv_saved_bytes),
            app.compact_status
        ));
        out.push_str(&format!(
            "| **A2** | Precompact backups (`--delete-backups`) | {} -> {} (reclaimed **{}**) · {} |\n",
            format_bytes(app.before_backup_bytes),
            format_bytes(app.after_backup_bytes),
            format_bytes(app.backup_saved_bytes),
            app.delete_backups_status
        ));
        out.push_str(&format!(
            "| **B** | WSL2 `drop_caches` (Docker-empty guard) | {} |\n",
            app.wsl_drop_caches_status
        ));
        out.push_str(&format!(
            "| **C1** | `clean purge-trash --older-than 7d` | purged {} folder(s) (**{}**) |\n",
            app.trash_purged_count,
            format_bytes(app.trash_purged_bytes)
        ));
        out.push_str(&format!(
            "| **C2** | Scratch prune (`> 12h`) | removed {} subdir(s) (**{}**) |\n\n",
            app.scratch_pruned_count,
            format_bytes(app.scratch_pruned_bytes)
        ));
    } else {
        out.push_str("## 🌿 oh-my-agy Eco Diagnostic (Read-Only)\n\n");
    }

    out.push_str("### 💾 Antigravity Conversations & Backups\n\n");
    out.push_str(&format!(
        "- **`.db` files**: {} (**{}**) · **sidecars (wal/shm)**: {} ({}) · **total**: **{}**\n",
        c.db_count,
        format_bytes(c.db_bytes),
        c.sidecar_count,
        format_bytes(c.sidecar_bytes),
        format_bytes(c.total_bytes)
    ));
    out.push_str(&format!(
        "- **DB Age Buckets**: `> 7d`: {} ({}) · `> 14d`: {} ({})\n",
        c.older_7d_count,
        format_bytes(c.older_7d_bytes),
        c.older_14d_count,
        format_bytes(c.older_14d_bytes)
    ));
    out.push_str(&format!(
        "- **`conversations_precompact/` Backups**: {} `.db` ({} files, **{}**, `> 24h`: {} file(s) / {})\n",
        c.precompact_db_count,
        c.precompact_file_count,
        format_bytes(c.precompact_bytes),
        c.precompact_older_24h_count,
        format_bytes(c.precompact_older_24h_bytes)
    ));

    if !c.top_dbs.is_empty() {
        out.push_str("\n| Top Largest `.db` | Size | Age |\n| :--- | ---: | ---: |\n");
        for db in &c.top_dbs {
            out.push_str(&format!(
                "| `{}` | {} | {} |\n",
                db.name,
                format_bytes(db.size_bytes),
                format_age(db.age_secs)
            ));
        }
    }

    out.push_str("\n### 🛰️ Live Sessions, WSL2/Docker & Throttle Stamps\n\n");
    out.push_str(&format!(
        "- **Live Sessions**: `agy` **{}** live / {} total · `omp` **{}** live / {} total\n",
        d.sessions.agy_live, d.sessions.agy_total, d.sessions.omp_live, d.sessions.omp_total
    ));
    if d.system.is_windows {
        let vm_txt = if d.system.vmmem_running {
            format!(
                "{} running (**{}**)",
                d.system.vmmem_process_name,
                format_bytes(d.system.vmmem_working_set_bytes)
            )
        } else {
            "not running".to_string()
        };
        let docker_txt = if !d.system.docker_check_ok {
            format!("unavailable ({})", d.system.docker_error)
        } else {
            format!("{} running container(s)", d.system.docker_containers.len())
        };
        out.push_str(&format!(
            "- **WSL2 / Docker**: `vmmemWSL`: {} · `docker ps -q`: {}\n",
            vm_txt, docker_txt
        ));
    }

    let fmt_stamp = |name: &str, st: &StampStatus| {
        if !st.exists {
            format!("`{}`: missing (ready)", name)
        } else {
            let age_txt = st.age_secs.map(format_age).unwrap_or_else(|| "?".to_string());
            let state = if st.cooldown_active { "cooldown" } else { "expired" };
            format!(
                "`{}`: {} ago ({} / {})",
                name,
                age_txt,
                state,
                format_age(st.cooldown_secs)
            )
        }
    };
    out.push_str(&format!(
        "- **Hook Stamps**: {} · {} · {}\n",
        fmt_stamp("proactive-scan", &d.proactive_scan_stamp),
        fmt_stamp("proactive-stop", &d.proactive_stop_stamp),
        fmt_stamp("auto-compact", &d.auto_compact_stamp)
    ));
    out.push_str(&format!(
        "- **Scratch (`$TEMP/oh-my-agy-scratch`)**: {} subdir(s) (**{}**) · `> 12h`: {} ({})\n",
        d.scratch.total_subdirs,
        format_bytes(d.scratch.total_bytes),
        d.scratch.older_subdirs,
        format_bytes(d.scratch.older_bytes)
    ));
    out.push_str(&format!(
        "- **Trash (`~/.cache/oh-my-agy/trash`)**: {} folder(s) (**{}**) · `> 7d`: {} ({})\n",
        d.trash.total_folders,
        format_bytes(d.trash.total_bytes),
        d.trash.older_folders,
        format_bytes(d.trash.older_bytes)
    ));

    if !d.recommendations.is_empty() && rep.apply.is_none() {
        out.push_str("\n### Next Steps\n\n");
        for r in &d.recommendations {
            out.push_str(&format!("- {}\n", r));
        }
    }

    out
}

fn print_eco_help() {
    println!(
        r#"oh-my-agy eco (skill `/agy-eco`) — Disk, Conversation DB & WSL2/Docker Eco Optimizer

USAGE:
  oh-my-agy eco [OPTIONS]

OPTIONS:
  --apply             Execute safe eco optimizations:
                        1) `agy conversations compact --yes` (lossless)
                        2) WSL2 pagecache drop ONLY if `docker ps -q` empty & `vmmemWSL` > 2 GiB
                        3) Purge trash >7d & prune `$TEMP/oh-my-agy-scratch/` >12h
  --delete-backups    With `--apply`, also run `agy conversations compact --yes --delete-backups`
                      to reclaim duplicated `conversations_precompact/` space
  --dry-run           Read-only diagnostic mode (default)
  --json              Output structured JSON
  --markdown          Output Markdown report (default)
"#
    );
}

pub fn cmd_eco(args: &[String]) -> i32 {
    let mut apply = false;
    let mut delete_backups = false;
    let mut as_json = false;

    for a in args {
        match a.as_str() {
            "--apply" => apply = true,
            "--delete-backups" => delete_backups = true,
            "--dry-run" => apply = false,
            "--json" => as_json = true,
            "--markdown" | "--md" => as_json = false,
            "-h" | "--help" | "help" => {
                print_eco_help();
                return 0;
            }
            other => {
                eprintln!("error: unknown eco flag '{}'", other);
                return 2;
            }
        }
    }

    if delete_backups && !apply {
        eprintln!("error: `--delete-backups` requires `--apply`");
        return 2;
    }

    let env = EcoEnv::default();
    let runner = RealEcoRunner;
    let rep = run_eco_with_runner(&env, apply, delete_backups, &runner);
    let _ = writeln!(io::stdout(), "{}", render_eco_report(&rep, as_json));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;
    use crate::time_util::{unix_nanos_now, write_stamp_secs};
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, SystemTime};

    struct MockEcoRunner {
        probe: SystemProbe,
        compact_calls: RefCell<Vec<bool>>,
        wsl_drop_calls: Cell<usize>,
        compact_err_locked: bool,
    }

    impl EcoRunner for MockEcoRunner {
        fn run_agy_compact(&self, delete_backups: bool) -> CmdRunOutcome {
            self.compact_calls.borrow_mut().push(delete_backups);
            if !delete_backups && self.compact_err_locked {
                CmdRunOutcome {
                    success: true,
                    benign_lock_warning: true,
                    summary: "completed with active open-db rename skips (benign)".to_string(),
                }
            } else {
                CmdRunOutcome {
                    success: true,
                    benign_lock_warning: false,
                    summary: "ok".to_string(),
                }
            }
        }

        fn probe_system(&self) -> SystemProbe {
            self.probe.clone()
        }

        fn run_wsl_drop_caches(&self) -> CmdRunOutcome {
            self.wsl_drop_calls.set(self.wsl_drop_calls.get() + 1);
            CmdRunOutcome {
                success: true,
                benign_lock_warning: false,
                summary: "dropped WSL2 pagecache".to_string(),
            }
        }
    }

    fn make_temp_env(name: &str) -> (PathBuf, EcoEnv) {
        let root = std::env::temp_dir().join(format!("oh-my-agy-eco-{}-{}", name, unix_nanos_now()));
        let gemini_dir = root.join(".gemini");
        let cli_dir = gemini_dir.join("antigravity-cli");
        let data_dir = cli_dir.join("oh-my-agy");
        let cache_dir = root.join("cache");
        let scratch_dir = root.join("scratch");
        fs::create_dir_all(cli_dir.join("conversations")).unwrap();
        fs::create_dir_all(cli_dir.join("conversations_precompact")).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();
        fs::create_dir_all(&scratch_dir).unwrap();
        let env = EcoEnv {
            gemini_dir,
            cli_dir,
            data_dir,
            cache_dir,
            scratch_dir,
            agy_sessions_dirs: vec![],
            include_live_ls: false,
            include_omp: false,
        };
        (root, env)
    }

    #[test]
    fn scans_conversations_precompact_and_top5_and_renders_json() {
        let (root, env) = make_temp_env("scan");
        let conv = env.cli_dir.join("conversations");
        let pre = env.cli_dir.join("conversations_precompact");

        for i in 0..7 {
            let p = conv.join(format!("conv-{}.db", i));
            let content = vec![b'a'; (i + 1) * 1024];
            fs::write(&p, content).unwrap();
            if i == 0 {
                let old = SystemTime::now() - Duration::from_secs(16 * 86_400);
                if let Ok(f) = fs::OpenOptions::new().write(true).open(&p) {
                    let _ = f.set_modified(old);
                }
            }
        }
        fs::write(conv.join("conv-0.db-wal"), vec![b'w'; 512]).unwrap();
        fs::write(pre.join("conv-0.db"), vec![b'b'; 2048]).unwrap();
        fs::write(pre.join("conv-0.db-wal"), vec![b'w'; 256]).unwrap();

        let now = unix_secs_now();
        write_stamp_secs(&env.cache_dir.join("proactive-scan.stamp"), now - 30).unwrap();

        let runner = MockEcoRunner {
            probe: SystemProbe {
                is_windows: true,
                vmmem_running: true,
                vmmem_process_name: "vmmemWSL".into(),
                vmmem_working_set_bytes: 9 * 1024 * 1024 * 1024,
                docker_available: true,
                docker_check_ok: true,
                docker_containers: vec!["365c1c7e5c64".into()],
                docker_error: String::new(),
            },
            compact_calls: RefCell::new(Vec::new()),
            wsl_drop_calls: Cell::new(0),
            compact_err_locked: false,
        };

        let rep = run_eco_with_runner(&env, false, false, &runner);
        assert_eq!(rep.diagnostic.conversations.db_count, 7);
        assert_eq!(rep.diagnostic.conversations.top_dbs.len(), 5);
        assert_eq!(rep.diagnostic.conversations.top_dbs[0].name, "conv-6.db");
        assert_eq!(rep.diagnostic.conversations.older_14d_count, 1);
        assert_eq!(rep.diagnostic.conversations.precompact_db_count, 1);
        assert_eq!(rep.diagnostic.conversations.precompact_file_count, 2);
        assert_eq!(rep.diagnostic.conversations.precompact_bytes, 2304);
        assert!(rep.diagnostic.proactive_scan_stamp.cooldown_active);

        let json_str = render_eco_report(&rep, true);
        let parsed = parse_json(&json_str).unwrap();
        assert_eq!(parsed.get_path(&["conversations", "db_count"]).and_then(|v| v.as_u64()), Some(7));
        assert_eq!(
            parsed
                .get_path(&["conversations", "precompact_bytes"])
                .and_then(|v| v.as_u64()),
            Some(2304)
        );
        assert_eq!(
            parsed
                .get_path(&["system", "docker_running_count"])
                .and_then(|v| v.as_u64()),
            Some(1)
        );
        assert_eq!(runner.wsl_drop_calls.get(), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn apply_skips_wsl_drop_caches_when_docker_ps_non_empty_and_runs_only_when_empty() {
        let (root, env) = make_temp_env("apply-docker");

        // 1. Docker non-empty -> MUST refuse WSL drop_caches
        let busy_runner = MockEcoRunner {
            probe: SystemProbe {
                is_windows: true,
                vmmem_running: true,
                vmmem_process_name: "vmmemWSL".into(),
                vmmem_working_set_bytes: 9 * 1024 * 1024 * 1024,
                docker_available: true,
                docker_check_ok: true,
                docker_containers: vec!["365c1c7e5c64".into()],
                docker_error: String::new(),
            },
            compact_calls: RefCell::new(Vec::new()),
            wsl_drop_calls: Cell::new(0),
            compact_err_locked: true,
        };
        let rep_busy = run_eco_with_runner(&env, true, false, &busy_runner);
        assert_eq!(busy_runner.wsl_drop_calls.get(), 0);
        assert_eq!(*busy_runner.compact_calls.borrow(), vec![false]);
        let app_busy = rep_busy.apply.as_ref().unwrap();
        assert!(app_busy
            .wsl_drop_caches_status
            .contains("skipped: docker container(s) active"));
        assert!(app_busy.delete_backups_status.contains("skipped"));

        // 2. Docker completely empty & vmmemWSL > 2 GiB + --delete-backups -> runs drop_caches and both compact steps
        let idle_runner = MockEcoRunner {
            probe: SystemProbe {
                is_windows: true,
                vmmem_running: true,
                vmmem_process_name: "vmmemWSL".into(),
                vmmem_working_set_bytes: 5 * 1024 * 1024 * 1024,
                docker_available: true,
                docker_check_ok: true,
                docker_containers: vec![],
                docker_error: String::new(),
            },
            compact_calls: RefCell::new(Vec::new()),
            wsl_drop_calls: Cell::new(0),
            compact_err_locked: false,
        };
        let rep_idle = run_eco_with_runner(&env, true, true, &idle_runner);
        assert_eq!(idle_runner.wsl_drop_calls.get(), 1);
        assert_eq!(*idle_runner.compact_calls.borrow(), vec![false, true]);
        assert!(rep_idle
            .apply
            .unwrap()
            .wsl_drop_caches_status
            .starts_with("executed:"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_tasklist_csv_and_benign_compact_warnings() {
        let csv = "\"vmmemWSL\",\"30944\",\"Services\",\"0\",\"9,007,560 K\"\r\n";
        let (name, bytes) = parse_tasklist_mem_bytes(csv).unwrap();
        assert_eq!(name, "vmmemWSL");
        assert_eq!(bytes, 9_007_560 * 1024);
        assert_eq!(
            parse_tasklist_mem_bytes("INFO: No tasks are running which match the specified criteria.\r\n"),
            None
        );
        assert_eq!(
            parse_docker_ps_q("365c1c7e5c64\n4d13b5996d5c\n\n"),
            vec!["365c1c7e5c64", "4d13b5996d5c"]
        );
        assert!(is_benign_compact_lock_output(
            "The process cannot access the file because it is being used by another process."
        ));
    }

    #[test]
    fn apply_prunes_old_scratch_and_old_trash_while_preserving_fresh() {
        let (root, env) = make_temp_env("prune");
        let old_scratch = env.scratch_dir.join("sess-old");
        let fresh_scratch = env.scratch_dir.join("sess-fresh");
        fs::create_dir_all(&old_scratch).unwrap();
        fs::create_dir_all(&fresh_scratch).unwrap();
        let old_s_file = old_scratch.join("a.log");
        fs::write(&old_s_file, vec![b's'; 2048]).unwrap();
        fs::write(fresh_scratch.join("b.log"), vec![b'f'; 512]).unwrap();

        let old_trash = env.cache_dir.join("trash").join("20261101-000000-aaaaaaaa");
        let fresh_trash = env.cache_dir.join("trash").join("20261201-000000-bbbbbbbb");
        fs::create_dir_all(&old_trash).unwrap();
        fs::create_dir_all(&fresh_trash).unwrap();
        let old_manifest = old_trash.join("manifest.jsonl");
        fs::write(&old_manifest, "{}\n").unwrap();
        fs::write(old_trash.join("payload.bin"), vec![b't'; 4096]).unwrap();
        fs::write(fresh_trash.join("manifest.jsonl"), "{}\n").unwrap();

        let backdate = |p: &Path, is_dir: bool, secs_ago: u64| {
            let mt = SystemTime::now() - Duration::from_secs(secs_ago);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                let mut oo = fs::OpenOptions::new();
                oo.write(true);
                if is_dir {
                    oo.custom_flags(0x0200_0000);
                }
                if let Ok(f) = oo.open(p) {
                    let _ = f.set_modified(mt);
                }
            }
            #[cfg(not(windows))]
            {
                let _ = is_dir;
                if let Ok(f) = fs::OpenOptions::new().read(true).open(p) {
                    let _ = f.set_modified(mt);
                }
            }
        };
        backdate(&old_s_file, false, 14 * 3600);
        backdate(&old_scratch, true, 14 * 3600);
        backdate(&old_manifest, false, 9 * 86_400);
        backdate(&old_trash, true, 9 * 86_400);

        let runner = MockEcoRunner {
            probe: SystemProbe::default(),
            compact_calls: RefCell::new(Vec::new()),
            wsl_drop_calls: Cell::new(0),
            compact_err_locked: false,
        };
        let rep = run_eco_with_runner(&env, true, false, &runner);
        let app = rep.apply.unwrap();
        assert_eq!(app.scratch_pruned_count, 1);
        assert!(app.scratch_pruned_bytes >= 2048);
        assert_eq!(app.trash_purged_count, 1);
        assert!(app.trash_purged_bytes >= 4096);
        assert!(!old_scratch.exists());
        assert!(fresh_scratch.exists());
        assert!(!old_trash.exists());
        assert!(fresh_trash.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
