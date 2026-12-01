use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
#[cfg(any(windows, test))]
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::config::home_dir;
use crate::json::{parse_json, to_json_compact, to_json_pretty, JsonValue};
use crate::ls::{collect_live_session_paths, normalize_dir_key};
use crate::time_util::{civil_from_days, unix_nanos_now, unix_secs_now};

const DEFAULT_MIN_AGE_SECS: u64 = 24 * 3600;
const DEFAULT_TEMP_AGE_SECS: u64 = 6 * 3600;
const DEFAULT_E2E_AGE_SECS: u64 = 3600;
const DEFAULT_EGO_AGE_SECS: u64 = 7 * 86_400;
const DEFAULT_PURGE_AGE_SECS: u64 = 7 * 86_400;
const SCRATCH_STOP_MAX_AGE_SECS: u64 = 12 * 3600;
pub const ANTI_LITTER_RECENT_WINDOW_SECS: u64 = 15 * 60;
const ASK_HUGE_DIR_BYTES: u64 = 500 * 1024 * 1024;
const MAX_LOCK_CHECK_FILES: usize = 64;

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detector {
    D1WindowsShellBugs,
    D2MkdtempAndE2eSprawl,
    D3LooseRootProbes,
    D4WorktreeAndUatSandboxes,
    D5AgedBrowserScratch,
    D6UatSandboxLitter,
}

impl Detector {
    pub fn as_str(&self) -> &'static str {
        match self {
            Detector::D1WindowsShellBugs => "D1_WINDOWS_SHELL_BUGS",
            Detector::D2MkdtempAndE2eSprawl => "D2_MKDTEMP_AND_E2E_SPRAWL",
            Detector::D3LooseRootProbes => "D3_LOOSE_ROOT_PROBES",
            Detector::D4WorktreeAndUatSandboxes => "D4_WORKTREE_AND_UAT_SANDBOXES",
            Detector::D5AgedBrowserScratch => "D5_AGED_BROWSER_SCRATCH",
            Detector::D6UatSandboxLitter => "D6_UAT_SANDBOX_LITTER",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "D1_WINDOWS_SHELL_BUGS" => Some(Detector::D1WindowsShellBugs),
            "D2_MKDTEMP_AND_E2E_SPRAWL" => Some(Detector::D2MkdtempAndE2eSprawl),
            "D3_LOOSE_ROOT_PROBES" => Some(Detector::D3LooseRootProbes),
            "D4_WORKTREE_AND_UAT_SANDBOXES" => Some(Detector::D4WorktreeAndUatSandboxes),
            "D5_AGED_BROWSER_SCRATCH" => Some(Detector::D5AgedBrowserScratch),
            "D6_UAT_SANDBOX_LITTER" => Some(Detector::D6UatSandboxLitter),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bucket {
    Safe,
    Ask,
    Guarded,
}

impl Bucket {
    pub fn as_str(&self) -> &'static str {
        match self {
            Bucket::Safe => "SAFE",
            Bucket::Ask => "ASK",
            Bucket::Guarded => "GUARDED",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "SAFE" => Some(Bucket::Safe),
            "ASK" => Some(Bucket::Ask),
            "GUARDED" => Some(Bucket::Guarded),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Markdown,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RootRoles {
    drive_root: bool,
    home: bool,
    projects: bool,
    worktree_pool: bool,
    temp: bool,
    ego: bool,
}

#[derive(Debug, Clone)]
pub struct CandidateItem {
    pub path: String,
    pub detector: Detector,
    pub bucket: Bucket,
    pub reasons: Vec<String>,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub is_root_file: bool,
    pub is_temp_scratch: bool,
    pub is_worktree: bool,
    pub parent_repo: String,
    pub patch_backup: String,
    pub age_secs: u64,
    pub threshold_secs: u64,
}

impl CandidateItem {
    fn to_json(&self) -> JsonValue {
        let mut m = BTreeMap::new();
        m.insert("path".into(), JsonValue::String(self.path.clone()));
        m.insert(
            "detector".into(),
            JsonValue::String(self.detector.as_str().to_string()),
        );
        m.insert(
            "bucket".into(),
            JsonValue::String(self.bucket.as_str().to_string()),
        );
        m.insert(
            "reasons".into(),
            JsonValue::Array(
                self.reasons
                    .iter()
                    .map(|r| JsonValue::String(r.clone()))
                    .collect(),
            ),
        );
        m.insert("size_bytes".into(), JsonValue::Number(self.size_bytes as f64));
        m.insert("is_dir".into(), JsonValue::Bool(self.is_dir));
        m.insert("is_root_file".into(), JsonValue::Bool(self.is_root_file));
        m.insert("is_temp_scratch".into(), JsonValue::Bool(self.is_temp_scratch));
        m.insert("is_worktree".into(), JsonValue::Bool(self.is_worktree));
        m.insert(
            "parent_repo".into(),
            JsonValue::String(self.parent_repo.clone()),
        );
        m.insert(
            "patch_backup".into(),
            JsonValue::String(self.patch_backup.clone()),
        );
        m.insert("age_secs".into(), JsonValue::Number(self.age_secs as f64));
        m.insert(
            "threshold_secs".into(),
            JsonValue::Number(self.threshold_secs as f64),
        );
        JsonValue::Object(m)
    }

    fn from_json(v: &JsonValue) -> Option<Self> {
        let path = v.get_str("path")?.to_string();
        let detector = Detector::from_str(v.get_str("detector")?)?;
        let bucket = Bucket::from_str(v.get_str("bucket")?)?;
        let reasons = v
            .get("reasons")
            .and_then(|x| x.as_arr())
            .map(|arr| {
                arr.iter()
                    .filter_map(|r| r.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            path,
            detector,
            bucket,
            reasons,
            size_bytes: v.get_u64("size_bytes").unwrap_or(0),
            is_dir: v.get_bool("is_dir").unwrap_or(false),
            is_root_file: v.get_bool("is_root_file").unwrap_or(false),
            is_temp_scratch: v.get_bool("is_temp_scratch").unwrap_or(false),
            is_worktree: v.get_bool("is_worktree").unwrap_or(false),
            parent_repo: v.get_str("parent_repo").unwrap_or("").to_string(),
            patch_backup: v.get_str("patch_backup").unwrap_or("").to_string(),
            age_secs: v.get_u64("age_secs").unwrap_or(0),
            threshold_secs: v.get_u64("threshold_secs").unwrap_or(DEFAULT_MIN_AGE_SECS),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct BucketSummary {
    pub safe_count: usize,
    pub safe_bytes: u64,
    pub guarded_count: usize,
    pub guarded_bytes: u64,
    pub ask_count: usize,
    pub ask_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub roots: Vec<PathBuf>,
    pub min_age_secs: u64,
    pub temp_age_secs: u64,
    pub e2e_age_secs: u64,
    pub ego_age_secs: u64,
    pub cache_dir: PathBuf,
    pub check_live_sessions: bool,
    pub extra_live_paths: Vec<PathBuf>,
    pub check_gh_pr_merged: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            min_age_secs: DEFAULT_MIN_AGE_SECS,
            temp_age_secs: DEFAULT_TEMP_AGE_SECS,
            e2e_age_secs: DEFAULT_E2E_AGE_SECS,
            ego_age_secs: DEFAULT_EGO_AGE_SECS,
            cache_dir: default_cache_dir(),
            check_live_sessions: true,
            extra_live_paths: Vec::new(),
            check_gh_pr_merged: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScanPlan {
    pub token: String,
    pub created_ts: i64,
    pub min_age_secs: u64,
    pub temp_age_secs: u64,
    pub e2e_age_secs: u64,
    pub ego_age_secs: u64,
    pub roots: Vec<String>,
    pub items: Vec<CandidateItem>,
    pub summary: BucketSummary,
    pub plan_path: PathBuf,
}

impl ScanPlan {
    fn to_json(&self) -> JsonValue {
        let mut sum = BTreeMap::new();
        sum.insert(
            "safe_count".into(),
            JsonValue::Number(self.summary.safe_count as f64),
        );
        sum.insert(
            "safe_bytes".into(),
            JsonValue::Number(self.summary.safe_bytes as f64),
        );
        sum.insert(
            "guarded_count".into(),
            JsonValue::Number(self.summary.guarded_count as f64),
        );
        sum.insert(
            "guarded_bytes".into(),
            JsonValue::Number(self.summary.guarded_bytes as f64),
        );
        sum.insert(
            "ask_count".into(),
            JsonValue::Number(self.summary.ask_count as f64),
        );
        sum.insert(
            "ask_bytes".into(),
            JsonValue::Number(self.summary.ask_bytes as f64),
        );

        let mut root = BTreeMap::new();
        root.insert("version".into(), JsonValue::Number(1.0));
        root.insert("token".into(), JsonValue::String(self.token.clone()));
        root.insert(
            "created_ts".into(),
            JsonValue::Number(self.created_ts as f64),
        );
        root.insert(
            "min_age_secs".into(),
            JsonValue::Number(self.min_age_secs as f64),
        );
        root.insert(
            "temp_age_secs".into(),
            JsonValue::Number(self.temp_age_secs as f64),
        );
        root.insert(
            "e2e_age_secs".into(),
            JsonValue::Number(self.e2e_age_secs as f64),
        );
        root.insert(
            "ego_age_secs".into(),
            JsonValue::Number(self.ego_age_secs as f64),
        );
        root.insert(
            "plan_path".into(),
            JsonValue::String(self.plan_path.display().to_string()),
        );
        root.insert(
            "roots".into(),
            JsonValue::Array(
                self.roots
                    .iter()
                    .map(|r| JsonValue::String(r.clone()))
                    .collect(),
            ),
        );
        root.insert("summary".into(), JsonValue::Object(sum));
        root.insert(
            "items".into(),
            JsonValue::Array(self.items.iter().map(|i| i.to_json()).collect()),
        );
        JsonValue::Object(root)
    }

    fn from_json(v: &JsonValue, plan_path: PathBuf) -> Result<Self, String> {
        let token = v
            .get_str("token")
            .ok_or_else(|| "plan JSON missing token".to_string())?
            .to_string();
        let items = v
            .get("items")
            .and_then(|x| x.as_arr())
            .ok_or_else(|| "plan JSON missing items array".to_string())?
            .iter()
            .filter_map(CandidateItem::from_json)
            .collect::<Vec<_>>();
        let roots = v
            .get("roots")
            .and_then(|x| x.as_arr())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let summary = summarize_items(&items);
        Ok(Self {
            token,
            created_ts: v.get("created_ts").and_then(|x| x.as_i64()).unwrap_or(0),
            min_age_secs: v.get_u64("min_age_secs").unwrap_or(DEFAULT_MIN_AGE_SECS),
            temp_age_secs: v.get_u64("temp_age_secs").unwrap_or(DEFAULT_TEMP_AGE_SECS),
            e2e_age_secs: v.get_u64("e2e_age_secs").unwrap_or(DEFAULT_E2E_AGE_SECS),
            ego_age_secs: v.get_u64("ego_age_secs").unwrap_or(DEFAULT_EGO_AGE_SECS),
            roots,
            items,
            summary,
            plan_path,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ApplyReport {
    pub token: String,
    pub hard: bool,
    pub trash_dir: Option<PathBuf>,
    pub applied_count: usize,
    pub applied_bytes: u64,
    pub skipped_recheck: Vec<(String, String)>,
    pub errors: Vec<(String, String)>,
    pub pruned_repos: Vec<String>,
    pub patch_backups: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct UndoReport {
    pub token: String,
    pub restored_count: usize,
    pub restored_bytes: u64,
    pub errors: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct PurgeReport {
    pub purged_count: usize,
    pub purged_bytes: u64,
    pub skipped_count: usize,
    pub errors: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct AntiLitterRoots {
    pub drive_root: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub projects: Option<PathBuf>,
}

impl Default for AntiLitterRoots {
    fn default() -> Self {
        let home = home_dir();
        #[cfg(windows)]
        let drive_root = Some(normalize_root_arg(
            &std::env::var("SystemDrive")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "C:".to_string()),
        ));
        #[cfg(not(windows))]
        let drive_root = None;

        #[cfg(windows)]
        let projects = Some(PathBuf::from(r"C:\Users\Projects"));
        #[cfg(not(windows))]
        let projects = Some(home.join("Projects"));

        Self {
            drive_root,
            home: Some(home),
            projects,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AntiLitterReport {
    pub token: String,
    pub quarantined: Vec<String>,
}

pub fn default_cache_dir() -> PathBuf {
    if let Ok(v) = std::env::var("OH_MY_AGY_CLEAN_CACHE") {
        let t = v.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    home_dir().join(".cache").join("oh-my-agy")
}

pub fn default_scratch_dir() -> PathBuf {
    std::env::temp_dir().join("oh-my-agy-scratch")
}

pub fn parse_duration_secs(raw: &str) -> Result<u64, String> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return Err("empty duration".to_string());
    }
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let num_str = &s[..split];
    let unit = &s[split..];
    if num_str.is_empty() {
        return Err(format!("invalid duration '{}'", raw));
    }
    let val: u64 = num_str
        .parse()
        .map_err(|_| format!("invalid duration '{}'", raw))?;
    let mult = match unit {
        "" | "s" | "sec" | "secs" => 1,
        "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3600,
        "d" | "day" | "days" => 86_400,
        "w" | "wk" | "wks" => 7 * 86_400,
        _ => return Err(format!("unknown duration unit in '{}'", raw)),
    };
    val.checked_mul(mult)
        .ok_or_else(|| format!("duration overflow '{}'", raw))
}

fn validate_token(raw: &str) -> Result<String, String> {
    let t = raw.trim().to_lowercase();
    if t.len() == 8 && t.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(t)
    } else {
        Err(format!(
            "invalid plan token '{}' (expected 8 hex characters from `oh-my-agy clean scan`)",
            raw
        ))
    }
}

fn generate_token() -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed) as u128;
    let pid = std::process::id() as u128;
    let mut x = unix_nanos_now() ^ (pid.wrapping_mul(0x9e37_79b9_7f4a_7c15)) ^ (seq << 24);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    format!("{:08x}", (x as u32))
}

pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn format_age(secs: u64) -> String {
    if secs >= 86_400 {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3600;
        if h > 0 {
            format!("{}d {}h", d, h)
        } else {
            format!("{}d", d)
        }
    } else if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m > 0 {
            format!("{}h {}m", h, m)
        } else {
            format!("{}h", h)
        }
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{}s", secs)
    }
}

fn format_compact_utc_stamp(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", y, m, d, hh, mm, ss)
}

fn normalize_path_key(p: &Path) -> String {
    normalize_dir_key(p)
}

fn normalize_root_arg(raw: &str) -> PathBuf {
    let t = raw.trim();
    #[cfg(windows)]
    {
        if t.len() == 2 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' {
            return PathBuf::from(format!("{}\\", t));
        }
    }
    PathBuf::from(t)
}

fn default_scan_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = home_dir();
    let temp = std::env::temp_dir();
    let ego = home.join("ego");

    #[cfg(windows)]
    {
        let sys_drive = std::env::var("SystemDrive")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "C:".to_string());
        let drive_root = normalize_root_arg(&sys_drive);
        roots.push(drive_root);
        roots.push(home.clone());
        let projects = PathBuf::from(r"C:\Users\Projects");
        if projects.is_dir() {
            roots.push(projects);
        }
        let cwt = PathBuf::from(r"C:\wt");
        if cwt.is_dir() {
            roots.push(cwt);
        }
        roots.push(temp);
        if ego.is_dir() {
            roots.push(ego);
        }
    }

    #[cfg(not(windows))]
    {
        roots.push(home.clone());
        let projects = home.join("Projects");
        if projects.is_dir() {
            roots.push(projects);
        }
        let wt = home.join("wt");
        if wt.is_dir() {
            roots.push(wt);
        }
        roots.push(temp);
        if ego.is_dir() {
            roots.push(ego);
        }
    }

    dedup_paths(roots)
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for p in paths {
        let key = normalize_path_key(&p);
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

fn infer_root_roles(root: &Path, explicit: bool) -> RootRoles {
    let key = normalize_path_key(root);
    let home_key = normalize_path_key(&home_dir());
    let temp_key = normalize_path_key(&std::env::temp_dir());
    let ego_key = normalize_path_key(&home_dir().join("ego"));
    let name_lower = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let mut roles = RootRoles {
        drive_root: false,
        home: false,
        projects: false,
        worktree_pool: false,
        temp: false,
        ego: false,
    };

    let is_windows_drive_root = cfg!(windows)
        && key.len() == 3
        && key.as_bytes()[0].is_ascii_alphabetic()
        && key.ends_with(":/");

    if is_windows_drive_root || key == "/" || name_lower == "c_root" || name_lower == "drive_c" {
        roles.drive_root = true;
    }
    if key == home_key || name_lower == "home" || name_lower == "userprofile" {
        roles.home = true;
    }
    if key == "c:/users/projects" || name_lower == "projects" {
        roles.projects = true;
    }
    if key == "c:/wt"
        || key.ends_with("/kilop-wt")
        || key.ends_with("/test-bot")
        || matches!(
            name_lower.as_str(),
            "wt" | "kilop-wt" | "test-bot" | "worktrees"
        )
    {
        if !roles.home {
            roles.worktree_pool = true;
        }
    }
    if key == temp_key || (!roles.drive_root && (name_lower == "temp" || name_lower == "tmp")) {
        roles.temp = true;
    }
    if key == ego_key || (explicit && name_lower == "ego") {
        roles.ego = true;
    }

    if explicit
        && !roles.drive_root
        && !roles.home
        && !roles.projects
        && !roles.worktree_pool
        && !roles.temp
        && !roles.ego
    {
        roles.drive_root = true;
        roles.home = true;
        roles.projects = true;
        roles.temp = true;
    }

    roles
}

// ============================================================================
// Rail 1: ReparsePoint / Junction / Symlink Guard
// ============================================================================

pub fn is_reparse_or_symlink(path: &Path) -> Result<bool, String> {
    let md = fs::symlink_metadata(path)
        .map_err(|e| format!("symlink_metadata failed for {}: {}", path.display(), e))?;
    if md.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (md.file_attributes() & 0x0400) != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn has_reparse_ancestor(path: &Path) -> Result<bool, String> {
    let mut cur = path.parent();
    while let Some(anc) = cur {
        if anc.parent().is_none() {
            break;
        }
        if is_reparse_or_symlink(anc)? {
            return Ok(true);
        }
        cur = anc.parent();
    }
    Ok(false)
}

// ============================================================================
// Rail 4: Live Process / Open-Lock Guard
// ============================================================================

#[cfg(windows)]
fn check_single_handle_locked(path: &Path, is_dir: bool) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const DELETE_RIGHT: u32 = 0x0001_0000;
    const SYNCHRONIZE_RIGHT: u32 = 0x0010_0000;

    let res = if is_dir {
        OpenOptions::new()
            .access_mode(DELETE_RIGHT | SYNCHRONIZE_RIGHT)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
    } else {
        OpenOptions::new().read(true).share_mode(0).open(path)
    };

    match res {
        Ok(_) => false,
        Err(e) => {
            matches!(e.raw_os_error(), Some(32) | Some(33) | Some(5))
                || e.kind() == std::io::ErrorKind::PermissionDenied
        }
    }
}

#[cfg(not(windows))]
fn check_single_handle_locked(path: &Path, is_dir: bool) -> bool {
    if is_dir {
        fs::read_dir(path).is_err()
    } else {
        File::open(path).is_err()
    }
}

fn is_path_or_descendant_locked(path: &Path, is_dir: bool, check_children: bool) -> bool {
    if check_single_handle_locked(path, is_dir) {
        return true;
    }
    if !is_dir || !check_children {
        return false;
    }

    let mut stack = vec![path.to_path_buf()];
    let mut checked = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            return true;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(md) = fs::symlink_metadata(&p) else {
                return true;
            };
            let is_reparse = {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    md.file_type().is_symlink() || (md.file_attributes() & 0x0400) != 0
                }
                #[cfg(not(windows))]
                {
                    md.file_type().is_symlink()
                }
            };
            if is_reparse {
                continue;
            }
            if md.is_dir() {
                let lower = entry.file_name().to_string_lossy().to_lowercase();
                if matches!(lower.as_str(), ".pnpm" | "node_modules" | "objects") {
                    continue;
                }
                if check_single_handle_locked(&p, true) {
                    return true;
                }
                stack.push(p);
            } else {
                checked += 1;
                if check_single_handle_locked(&p, false) {
                    return true;
                }
                if checked >= MAX_LOCK_CHECK_FILES {
                    return false;
                }
            }
        }
    }
    false
}

// ============================================================================
// Cross-Engine LIVE_SESSION Guard (`omp` + `agy`)
// ============================================================================

fn is_broad_container_root(norm_key: &str) -> bool {
    if norm_key == "/" || (cfg!(windows) && norm_key.len() <= 3 && norm_key.ends_with(":/")) {
        return true;
    }
    let home_key = normalize_path_key(&home_dir());
    let temp_key = normalize_path_key(&std::env::temp_dir());
    let ego_key = normalize_path_key(&home_dir().join("ego"));
    if norm_key == home_key || norm_key == temp_key || norm_key == ego_key {
        return true;
    }
    matches!(
        norm_key,
        "c:/users/projects"
            | "c:/wt"
            | "c:/users/projects/kilop-wt"
            | "c:/users/projects/wt"
            | "c:/users/projects/test-bot"
    )
}

fn matches_live_session(candidate: &Path, live_paths: &[PathBuf]) -> bool {
    if live_paths.is_empty() {
        return false;
    }
    let cand_key = normalize_path_key(candidate);
    for live in live_paths {
        let live_key = normalize_path_key(live);
        if live_key.is_empty() {
            continue;
        }
        if cand_key == live_key {
            return true;
        }
        // Live session points inside this candidate dir -> candidate MUST NOT be touched
        if live_key.starts_with(&format!("{}/", cand_key)) {
            return true;
        }
        // Candidate is inside a live workspace (only when live_key is a specific repo/workspace, not `~` or `C:\`)
        if !is_broad_container_root(&live_key) && cand_key.starts_with(&format!("{}/", live_key)) {
            return true;
        }
    }
    false
}

// ============================================================================
// Recursive Tree Inspection (Non-Following ReparseGuard + Latest Mtime + Secrets)
// ============================================================================

struct TreeStats {
    size_bytes: u64,
    latest_mtime: Option<SystemTime>,
    contains_banned_secret_or_db: bool,
    has_unreadable_entry: bool,
    has_git_subdir: bool,
}

fn is_env_secret_name(lower_name: &str) -> bool {
    if !lower_name.starts_with(".env") {
        return false;
    }
    !matches!(
        lower_name,
        ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
    )
}

fn is_banned_content_file(path: &Path, lower_name: &str, is_temp_scratch: bool) -> bool {
    if is_env_secret_name(lower_name) {
        return true;
    }
    if lower_name.ends_with(".pem")
        || lower_name.ends_with(".key")
        || lower_name.ends_with(".gguf")
        || lower_name.ends_with(".safetensors")
        || lower_name.ends_with(".onnx")
    {
        return true;
    }
    if lower_name == "models.yml" && normalize_path_key(path).contains("/.omp/agent/models.yml") {
        return true;
    }
    if !is_temp_scratch
        && (lower_name.ends_with(".db")
            || lower_name.ends_with(".sqlite")
            || lower_name.ends_with(".sqlite3"))
    {
        return true;
    }
    if lower_name.ends_with(".bin") {
        let norm = normalize_path_key(path);
        if norm.contains("/.cache/models/") || norm.contains("/models/") {
            return true;
        }
    }
    false
}

fn inspect_tree(path: &Path, is_dir: bool, is_temp_scratch: bool) -> TreeStats {
    let root_md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => {
            return TreeStats {
                size_bytes: 0,
                latest_mtime: None,
                contains_banned_secret_or_db: false,
                has_unreadable_entry: true,
                has_git_subdir: false,
            };
        }
    };

    let mut stats = TreeStats {
        size_bytes: if is_dir { 0 } else { root_md.len() },
        latest_mtime: root_md.modified().ok(),
        contains_banned_secret_or_db: false,
        has_unreadable_entry: false,
        has_git_subdir: false,
    };

    if !is_dir {
        let lower = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        if is_banned_content_file(path, &lower, is_temp_scratch) {
            stats.contains_banned_secret_or_db = true;
        }
        return stats;
    }

    let mut stack = vec![path.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            stats.has_unreadable_entry = true;
            continue;
        };
        for entry in rd.flatten() {
            let child = entry.path();
            let Ok(md) = fs::symlink_metadata(&child) else {
                stats.has_unreadable_entry = true;
                continue;
            };
            if let Ok(mt) = md.modified() {
                stats.latest_mtime = Some(match stats.latest_mtime {
                    Some(prev) => prev.max(mt),
                    None => mt,
                });
            }
            let is_reparse = {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    md.file_type().is_symlink() || (md.file_attributes() & 0x0400) != 0
                }
                #[cfg(not(windows))]
                {
                    md.file_type().is_symlink()
                }
            };
            if is_reparse {
                continue;
            }
            let name_lower = entry.file_name().to_string_lossy().to_lowercase();
            if name_lower == ".git" {
                stats.has_git_subdir = true;
            }
            if md.is_dir() {
                if matches!(name_lower.as_str(), ".ssh" | ".gnupg" | ".8sync" | ".encore") {
                    stats.contains_banned_secret_or_db = true;
                }
                stack.push(child);
            } else {
                stats.size_bytes = stats.size_bytes.saturating_add(md.len());
                if is_banned_content_file(&child, &name_lower, is_temp_scratch) {
                    stats.contains_banned_secret_or_db = true;
                }
            }
        }
    }
    stats
}

fn age_from_mtime(latest_mtime: Option<SystemTime>, now: SystemTime) -> u64 {
    match latest_mtime {
        Some(mt) => now.duration_since(mt).map(|d| d.as_secs()).unwrap_or(0),
        None => 0,
    }
}

// ============================================================================
// Rail 2: Hard BAN Denylist
// ============================================================================

fn check_ban_denylist(
    path: &Path,
    is_dir: bool,
    is_root_file: bool,
    is_temp_scratch: bool,
    contains_banned_content: bool,
) -> bool {
    let norm = normalize_path_key(path);
    let name_lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    if norm.contains("/.cache/oh-my-agy") || norm.ends_with("/oh-my-agy-scratch") {
        return true;
    }

    if norm.ends_with("/projects/kilop") || norm.ends_with("/projects/kilop-work") {
        return true;
    }

    let os_dirs = [
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "$recycle.bin",
        "system volume information",
        "recovery",
        "perflogs",
        "documents and settings",
        "users",
    ];
    if is_dir && os_dirs.contains(&name_lower.as_str()) {
        let is_top_os = path.parent().and_then(|p| p.parent()).is_none() || norm.starts_with("c:/");
        if is_top_os {
            return true;
        }
    }

    if !is_dir {
        if matches!(
            name_lower.as_str(),
            "bootmgr"
                | "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
                | "appverifui.dll"
                | "vfcompat.dll"
        ) {
            return true;
        }
        if is_root_file
            && (name_lower.ends_with(".dll")
                || name_lower.ends_with(".sys")
                || name_lower.ends_with(".exe")
                || name_lower.ends_with(".msi"))
        {
            return true;
        }
        if name_lower.starts_with("ntuser") {
            return true;
        }
        if matches!(
            name_lower.as_str(),
            "agents.md"
                | "claude.md"
                | "changelog.md"
                | ".gitconfig"
                | ".bashrc"
                | ".bash_profile"
                | ".zshrc"
                | ".claude.json"
        ) {
            return true;
        }
        if is_banned_content_file(path, &name_lower, is_temp_scratch) {
            return true;
        }
    }

    if matches!(
        name_lower.as_str(),
        ".ssh"
            | ".gnupg"
            | ".omp"
            | ".encore"
            | ".gemini"
            | ".8sync"
            | ".cargo"
            | ".rustup"
            | ".local"
            | ".config"
            | ".cache"
            | "appdata"
            | "su-code"
            | "works"
            | "documents"
            | "desktop"
            | "downloads"
            | "pictures"
            | "videos"
            | "music"
            | "contacts"
            | "favorites"
            | "links"
            | "saved games"
            | "searches"
            | "onedrive"
    ) {
        return true;
    }

    if norm.contains("/appdata/local/ego-lite/user data")
        || norm.contains("/.omp/agent/models.yml")
        || norm.contains("/.gemini/antigravity-cli")
    {
        return true;
    }

    if let Some(parent_name) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        if parent_name.eq_ignore_ascii_case("projects") && is_dir {
            let is_known_project_scratch = matches!(
                name_lower.as_str(),
                "admin" | ".mumunx" | "kilop-wt" | "wt" | "test-bot" | "ego-g"
            ) || name_lower.starts_with("_rescue-")
                || (name_lower.starts_with("ego-g")
                    && name_lower[5..].chars().all(|c| c.is_ascii_digit()))
                || name_lower.starts_with(".review-")
                || name_lower.starts_with(".tmp-")
                || name_lower.starts_with("ziz-")
                || name_lower.contains("-uat")
                || name_lower.starts_with("uat-");
            if !is_known_project_scratch {
                return true;
            }
        }
    }

    contains_banned_content
}

// ============================================================================
// Rail 5: Worktree Git Guard + Merged-PR Detection & Patch Backup
// ============================================================================

#[derive(Debug, Clone, Default)]
struct GitCheck {
    is_worktree: bool,
    parent_repo: String,
    branch: String,
    head_oid: String,
    base_ref: String,
    is_merged: bool,
    reasons: Vec<String>,
}

fn run_git_readonly(dir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("git exec failed: {}", e))
}

fn push_unique(vec: &mut Vec<String>, item: String) {
    if !vec.contains(&item) {
        vec.push(item);
    }
}

fn resolve_parent_repo(worktree_dir: &Path) -> String {
    if let Ok(out) = run_git_readonly(worktree_dir, &["rev-parse", "--git-common-dir"]) {
        if out.status.success() {
            let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !raw.is_empty() {
                let gd = if Path::new(&raw).is_absolute() {
                    PathBuf::from(&raw)
                } else {
                    worktree_dir.join(&raw)
                };
                if let Some(parent) = gd.parent() {
                    if let Ok(canon) = fs::canonicalize(parent) {
                        return canon.display().to_string();
                    }
                    return parent.display().to_string();
                }
            }
        }
    }
    String::new()
}

fn parse_porcelain_v2(
    stdout: &str,
) -> (
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
    Option<u64>,
    u64,
    u64,
) {
    let mut head_oid: Option<String> = None;
    let mut branch: Option<String> = None;
    let mut detached = false;
    let mut upstream_name: Option<String> = None;
    let mut ahead: Option<u64> = None;
    let mut stash_count: u64 = 0;
    let mut dirty_count: u64 = 0;

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            let oid = rest.trim();
            if oid != "(initial)" && !oid.is_empty() {
                head_oid = Some(oid.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            let h = rest.trim();
            if h == "(detached)" {
                detached = true;
            } else if !h.is_empty() {
                branch = Some(h.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            let u = rest.trim();
            if !u.is_empty() {
                upstream_name = Some(u.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for part in rest.split_whitespace() {
                if let Some(a) = part.strip_prefix('+') {
                    ahead = a.parse::<u64>().ok();
                }
            }
        } else if let Some(rest) = line.strip_prefix("# stash ") {
            stash_count = rest.trim().parse::<u64>().unwrap_or(0);
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            dirty_count += 1;
        }
    }

    (
        head_oid,
        branch,
        detached,
        upstream_name,
        ahead,
        stash_count,
        dirty_count,
    )
}

fn check_gh_pr_merged(dir: &Path, branch: &str, local_head: &str) -> bool {
    if branch.is_empty() || matches!(branch, "main" | "master") {
        return false;
    }
    let Ok(rem_out) = run_git_readonly(dir, &["remote", "get-url", "origin"]) else {
        return false;
    };
    if !rem_out.status.success() {
        return false;
    }
    let remote = String::from_utf8_lossy(&rem_out.stdout).trim().to_string();
    if !remote.contains("github.com") {
        return false;
    }

    let out = Command::new("gh")
        .arg("pr")
        .arg("list")
        .arg("--head")
        .arg(branch)
        .arg("--state")
        .arg("merged")
        .arg("--json")
        .arg("number,headRefOid")
        .arg("--limit")
        .arg("1")
        .current_dir(dir)
        .env("GH_PROMPT_DISABLED", "1")
        .output();

    let Ok(o) = out else {
        return false;
    };
    if !o.status.success() {
        return false;
    }
    let raw = String::from_utf8_lossy(&o.stdout);
    let Ok(val) = parse_json(&raw) else {
        return false;
    };
    let Some(arr) = val.as_arr() else {
        return false;
    };
    if let Some(first) = arr.first() {
        if let Some(pr_oid) = first.get_str("headRefOid") {
            if !local_head.is_empty() && pr_oid != local_head {
                return false;
            }
        }
        return true;
    }
    false
}

fn check_git_cherry_all_applied(dir: &Path, base_ref: &str) -> bool {
    let Ok(o) = run_git_readonly(dir, &["cherry", base_ref, "HEAD"]) else {
        return false;
    };
    if !o.status.success() {
        return false;
    }
    let txt = String::from_utf8_lossy(&o.stdout);
    let mut any = false;
    for line in txt.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        any = true;
        if !t.starts_with('-') {
            return false;
        }
    }
    any
}

fn inspect_git_checkout(dir: &Path, check_gh_pr: bool) -> GitCheck {
    let dot_git = dir.join(".git");
    if !dot_git.exists() {
        return GitCheck::default();
    }

    let is_worktree = dot_git.is_file();
    let parent_repo = if is_worktree {
        resolve_parent_repo(dir)
    } else {
        String::new()
    };

    let mut check = GitCheck {
        is_worktree,
        parent_repo,
        branch: String::new(),
        head_oid: String::new(),
        base_ref: String::new(),
        is_merged: false,
        reasons: Vec::new(),
    };

    // Fast single-spawn status check (branch, detached, upstream, ahead, stash, dirty)
    let status_out = match run_git_readonly(
        dir,
        &["status", "--porcelain=v2", "--branch", "--show-stash"],
    ) {
        Ok(o) if o.status.success() => o,
        _ => {
            push_unique(&mut check.reasons, "git-error".to_string());
            return check;
        }
    };
    let status_txt = String::from_utf8_lossy(&status_out.stdout);
    let (head_oid_opt, branch_opt, detached, upstream_opt, ahead_opt, stash_count, dirty_count) =
        parse_porcelain_v2(&status_txt);

    check.head_oid = head_oid_opt.unwrap_or_default();
    check.branch = branch_opt.unwrap_or_default();

    if detached {
        push_unique(&mut check.reasons, "detached-head".to_string());
        push_unique(&mut check.reasons, "unmerged".to_string());
    }
    if dirty_count > 0 {
        push_unique(&mut check.reasons, format!("dirty={}", dirty_count));
    }
    if stash_count > 0 {
        push_unique(&mut check.reasons, format!("stash={}", stash_count));
    }

    // Resolve best base ref
    let mut base_ref: Option<&'static str> = None;
    for candidate in ["origin/main", "main", "origin/master", "master"] {
        if let Ok(o) = run_git_readonly(dir, &["rev-parse", "--verify", "--quiet", candidate]) {
            if o.status.success() {
                base_ref = Some(candidate);
                break;
            }
        }
    }
    if let Some(b) = base_ref {
        check.base_ref = b.to_string();
    }

    // Check merged status (normal ancestor OR cherry/squash-merged PR)
    let mut is_ancestor = false;
    if let Some(base) = base_ref {
        if !detached {
            if let Ok(o) = run_git_readonly(dir, &["merge-base", "--is-ancestor", "HEAD", base]) {
                if o.status.success() {
                    is_ancestor = true;
                }
            }
        }
    }

    let mut squash_merged = false;
    if !is_ancestor && !detached {
        if let Some(base) = base_ref {
            if check_git_cherry_all_applied(dir, base) {
                squash_merged = true;
            }
        }
        if !squash_merged && check_gh_pr && dirty_count == 0 && stash_count == 0 {
            if check_gh_pr_merged(dir, &check.branch, &check.head_oid) {
                squash_merged = true;
            }
        }
    }

    check.is_merged = is_ancestor || squash_merged;

    // Unpushed check
    let upstream_is_base = upstream_opt.as_deref() == base_ref;
    if upstream_opt.is_some() && !upstream_is_base {
        if let Some(ahead) = ahead_opt {
            if ahead > 0 {
                push_unique(&mut check.reasons, format!("unpushed={}", ahead));
            }
        } else if !squash_merged {
            push_unique(&mut check.reasons, "unpushed".to_string());
        }
    } else if !squash_merged {
        if let Some(base) = base_ref {
            let range = format!("{}..HEAD", base);
            match run_git_readonly(dir, &["rev-list", "--count", &range]) {
                Ok(o) if o.status.success() => {
                    let count = String::from_utf8_lossy(&o.stdout)
                        .trim()
                        .parse::<u64>()
                        .unwrap_or(1);
                    if count > 0 {
                        push_unique(&mut check.reasons, format!("unpushed={}", count));
                    }
                }
                _ => push_unique(&mut check.reasons, "unpushed".to_string()),
            }
        } else {
            push_unique(&mut check.reasons, "unpushed".to_string());
        }
    }

    if !check.is_merged && !detached {
        push_unique(&mut check.reasons, "unmerged".to_string());
    }

    check
}

fn collect_nested_git_reasons(dir: &Path, check_gh_pr: bool) -> Vec<String> {
    let mut reasons = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            let child = entry.path();
            let Ok(md) = fs::symlink_metadata(&child) else {
                continue;
            };
            let is_reparse = {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    md.file_type().is_symlink() || (md.file_attributes() & 0x0400) != 0
                }
                #[cfg(not(windows))]
                {
                    md.file_type().is_symlink()
                }
            };
            if is_reparse || !md.is_dir() {
                continue;
            }
            if child.join(".git").exists() {
                let gc = inspect_git_checkout(&child, check_gh_pr);
                for r in gc.reasons {
                    push_unique(&mut reasons, r);
                }
            } else {
                stack.push(child);
            }
        }
    }
    reasons
}

fn write_merged_wt_patch_backup(
    worktree_dir: &Path,
    gc: &GitCheck,
    cache_dir: &Path,
) -> Result<PathBuf, String> {
    let patches_dir = cache_dir.join("merged-wt-patches");
    fs::create_dir_all(&patches_dir)
        .map_err(|e| format!("failed to create {}: {}", patches_dir.display(), e))?;

    let leaf = sanitize_trash_leaf(worktree_dir);
    let ts = unix_secs_now();
    let patch_path = patches_dir.join(format!("{}-{}.patch", leaf, ts));

    let mut body = format!(
        "# oh-my-agy safety patch backup\n# worktree: {}\n# branch: {}\n# head: {}\n# base: {}\n\n",
        worktree_dir.display(),
        if gc.branch.is_empty() { "HEAD" } else { &gc.branch },
        if gc.head_oid.is_empty() { "unknown" } else { &gc.head_oid },
        if gc.base_ref.is_empty() { "HEAD" } else { &gc.base_ref }
    );

    if !gc.base_ref.is_empty() {
        if let Ok(mb_out) = run_git_readonly(worktree_dir, &["merge-base", &gc.base_ref, "HEAD"]) {
            if mb_out.status.success() {
                let mb = String::from_utf8_lossy(&mb_out.stdout).trim().to_string();
                if !mb.is_empty() {
                    let range = format!("{}..HEAD", mb);
                    if let Ok(diff_out) = run_git_readonly(worktree_dir, &["diff", &range]) {
                        if diff_out.status.success() {
                            let diff_txt = String::from_utf8_lossy(&diff_out.stdout);
                            if !diff_txt.trim().is_empty() {
                                body.push_str(&diff_txt);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(log_out) = run_git_readonly(worktree_dir, &["log", "-n", "5", "--oneline"]) {
        if log_out.status.success() {
            let log_txt = String::from_utf8_lossy(&log_out.stdout);
            if !log_txt.trim().is_empty() {
                body.push_str("\n# Recent commits:\n");
                for line in log_txt.lines() {
                    body.push_str("#   ");
                    body.push_str(line);
                    body.push('\n');
                }
            }
        }
    }

    write_atomic_file(&patch_path, &body)?;
    Ok(patch_path)
}

// ============================================================================
// Candidate Evaluation & Classification (All 6+ Rails)
// ============================================================================

struct EvalSpec {
    detector: Detector,
    threshold_secs: u64,
    is_root_file: bool,
    is_temp_scratch: bool,
    ambiguous_reason: Option<&'static str>,
}

fn evaluate_candidate(
    path: &Path,
    spec: &EvalSpec,
    now: SystemTime,
    live_paths: &[PathBuf],
    cache_dir: &Path,
    check_gh_pr: bool,
    write_patch_if_safe_merged: bool,
) -> CandidateItem {
    let mut reasons = Vec::new();

    // Rail 1: ReparsePoint / Junction / Symlink Guard
    let reparse_blocked = match has_reparse_ancestor(path) {
        Ok(true) => true,
        Ok(false) => match is_reparse_or_symlink(path) {
            Ok(b) => b,
            Err(_) => {
                push_unique(&mut reasons, "stat-error".to_string());
                false
            }
        },
        Err(_) => {
            push_unique(&mut reasons, "stat-error".to_string());
            false
        }
    };
    if reparse_blocked {
        push_unique(&mut reasons, "reparse-point".to_string());
        let is_dir = fs::symlink_metadata(path).map(|m| m.is_dir()).unwrap_or(false);
        return CandidateItem {
            path: path.display().to_string(),
            detector: spec.detector,
            bucket: Bucket::Guarded,
            reasons,
            size_bytes: 0,
            is_dir,
            is_root_file: spec.is_root_file,
            is_temp_scratch: spec.is_temp_scratch,
            is_worktree: false,
            parent_repo: String::new(),
            patch_backup: String::new(),
            age_secs: 0,
            threshold_secs: spec.threshold_secs,
        };
    }

    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => {
            push_unique(&mut reasons, "stat-error".to_string());
            return CandidateItem {
                path: path.display().to_string(),
                detector: spec.detector,
                bucket: Bucket::Guarded,
                reasons,
                size_bytes: 0,
                is_dir: false,
                is_root_file: spec.is_root_file,
                is_temp_scratch: spec.is_temp_scratch,
                is_worktree: false,
                parent_repo: String::new(),
                patch_backup: String::new(),
                age_secs: 0,
                threshold_secs: spec.threshold_secs,
            };
        }
    };
    let is_dir = md.is_dir();

    // Live-Session Cross-Engine Guard (`omp` + `agy`)
    if matches_live_session(path, live_paths) {
        push_unique(&mut reasons, "live-session".to_string());
    }

    // Single-pass tree inspection (non-following)
    let tree = inspect_tree(path, is_dir, spec.is_temp_scratch);
    let age_secs = age_from_mtime(tree.latest_mtime, now);

    // Rail 2: Hard BAN Denylist
    if check_ban_denylist(
        path,
        is_dir,
        spec.is_root_file,
        spec.is_temp_scratch,
        tree.contains_banned_secret_or_db,
    ) {
        push_unique(&mut reasons, "protected-ban".to_string());
    }

    if tree.has_unreadable_entry {
        push_unique(&mut reasons, "unreadable".to_string());
    }

    // Rail 3: Age Gate
    if age_secs < spec.threshold_secs {
        push_unique(
            &mut reasons,
            format!("age<{}", format_age(spec.threshold_secs)),
        );
    }

    // Rail 5: Worktree Git Guard
    let mut is_worktree = false;
    let mut parent_repo = String::new();
    let mut git_check: Option<GitCheck> = None;
    if is_dir {
        if path.join(".git").exists() {
            let gc = inspect_git_checkout(path, check_gh_pr);
            is_worktree = gc.is_worktree;
            parent_repo = gc.parent_repo.clone();
            for r in &gc.reasons {
                push_unique(&mut reasons, r.clone());
            }
            git_check = Some(gc);
        } else if tree.has_git_subdir {
            for r in collect_nested_git_reasons(path, check_gh_pr) {
                push_unique(&mut reasons, r);
            }
        }
    }

    // Rail 4: Live Process / Open-Lock Guard (deep child probes only when needed for speed)
    let deep_lock_probe = !is_dir || reasons.is_empty();
    if is_path_or_descendant_locked(path, is_dir, deep_lock_probe) {
        push_unique(&mut reasons, "open-pid".to_string());
    }

    let mut patch_backup = String::new();
    let bucket = if !reasons.is_empty() {
        Bucket::Guarded
    } else if let Some(amb) = spec.ambiguous_reason {
        push_unique(&mut reasons, amb.to_string());
        Bucket::Ask
    } else if is_dir && tree.size_bytes >= ASK_HUGE_DIR_BYTES && !is_worktree {
        push_unique(&mut reasons, "size>=500MB".to_string());
        Bucket::Ask
    } else {
        // Already-merged worktree -> write safety diff patch backup before marking SAFE
        if let Some(gc) = &git_check {
            if gc.is_merged && write_patch_if_safe_merged {
                match write_merged_wt_patch_backup(path, gc, cache_dir) {
                    Ok(p) => patch_backup = p.display().to_string(),
                    Err(_) => {
                        push_unique(&mut reasons, "patch-backup-failed".to_string());
                    }
                }
            }
        }
        if reasons.is_empty() {
            Bucket::Safe
        } else {
            Bucket::Guarded
        }
    };

    CandidateItem {
        path: path.display().to_string(),
        detector: spec.detector,
        bucket,
        reasons,
        size_bytes: tree.size_bytes,
        is_dir,
        is_root_file: spec.is_root_file,
        is_temp_scratch: spec.is_temp_scratch,
        is_worktree,
        parent_repo,
        patch_backup,
        age_secs,
        threshold_secs: spec.threshold_secs,
    }
}

// ============================================================================
// Pattern Matchers for D1..D6
// ============================================================================

fn is_d1_shell_bug(name: &str, name_lower: &str, is_dir: bool, roles: RootRoles) -> bool {
    if name_lower == ".null" || name_lower == ".mumunx" || name == "~" {
        return true;
    }
    if !is_dir && name.starts_with('-') && name.len() > 1 {
        return true;
    }
    if is_dir && (roles.drive_root || roles.projects || roles.home) && name_lower == "admin" {
        return true;
    }
    if is_dir
        && roles.drive_root
        && name.len() == 1
        && name.as_bytes()[0].is_ascii_lowercase()
    {
        return true;
    }
    false
}

fn is_d6_uat_litter(name_lower: &str, is_dir: bool, roles: RootRoles) -> Option<u64> {
    if roles.temp && name_lower.starts_with("kilop-e2e-") {
        return Some(1); // sentinel for e2e_age_secs
    }
    if !is_dir && name_lower.starts_with("hq-uat") && name_lower.ends_with(".png") {
        return Some(0);
    }
    if is_dir && name_lower == "pwqa" {
        return Some(0);
    }
    if name_lower.contains("-uat") || name_lower.starts_with("uat-") {
        return Some(0);
    }
    None
}

fn is_d2_sprawl(name_lower: &str, is_dir: bool, roles: RootRoles) -> bool {
    if name_lower == "oh-my-agy-scratch" {
        return false;
    }
    if name_lower.starts_with("ziz-classify-home-") || name_lower.starts_with("ziz-smoke-home") {
        return true;
    }
    if (roles.projects || roles.home || roles.temp)
        && (name_lower.starts_with(".review-") || name_lower.starts_with(".tmp-"))
    {
        return true;
    }
    if roles.temp {
        if name_lower.starts_with("ziz-")
            || name_lower.starts_with("codex-artifact-session-")
            || name_lower.starts_with("playwright")
            || name_lower.starts_with("patrol-test-")
            || name_lower.starts_with("deep-scan-")
            || name_lower.starts_with("eco-")
            || name_lower.starts_with("tmp")
            || name_lower.starts_with("vite")
            || name_lower.starts_with("tsx")
            || name_lower.starts_with("cargo")
            || name_lower.starts_with("claude")
            || name_lower.starts_with("omp")
            || name_lower.starts_with("8sync")
            || name_lower.starts_with("agy")
        {
            return true;
        }
        if !is_dir && name_lower.ends_with(".tmp") {
            return true;
        }
    }
    false
}

fn is_digits_prefix_log(name_lower: &str, prefix: &str) -> bool {
    if let Some(rest) = name_lower.strip_prefix(prefix) {
        if let Some(stem) = rest.strip_suffix(".log") {
            return !stem.is_empty() && stem.chars().all(|c| c.is_ascii_digit());
        }
    }
    false
}

fn match_d3_drive_root(name_lower: &str, is_dir: bool, min_age_secs: u64) -> Option<EvalSpec> {
    if is_dir {
        let is_scratch_dir = matches!(name_lower, "temp" | "tmp" | "nope" | "digest-smoke")
            || name_lower.starts_with("ear-check-")
            || name_lower.starts_with("tmp_")
            || name_lower.starts_with("tmp-");
        if is_scratch_dir {
            return Some(EvalSpec {
                detector: Detector::D3LooseRootProbes,
                threshold_secs: min_age_secs,
                is_root_file: false,
                is_temp_scratch: false,
                ambiguous_reason: None,
            });
        }
        return None;
    }

    let probe_ext = name_lower.ends_with(".tmp")
        || name_lower.ends_with(".log")
        || name_lower.ends_with(".cjs")
        || name_lower.ends_with(".mjs")
        || name_lower.ends_with(".js")
        || name_lower.ends_with(".ps1")
        || name_lower.ends_with(".sh")
        || name_lower.ends_with(".py")
        || name_lower.ends_with(".txt")
        || name_lower.ends_with(".md")
        || name_lower.ends_with(".html")
        || name_lower.ends_with(".diff")
        || name_lower.ends_with(".patch")
        || name_lower.ends_with(".out")
        || name_lower.ends_with(".err");

    let ban_root_ext = name_lower.ends_with(".dll")
        || name_lower.ends_with(".sys")
        || name_lower.ends_with(".exe")
        || name_lower.ends_with(".msi")
        || matches!(
            name_lower,
            "bootmgr" | "pagefile.sys" | "hiberfil.sys" | "swapfile.sys"
        );

    let ambiguous_reason = if probe_ext || ban_root_ext {
        None
    } else {
        Some("ambiguous-root-file")
    };

    Some(EvalSpec {
        detector: Detector::D3LooseRootProbes,
        threshold_secs: min_age_secs,
        is_root_file: true,
        is_temp_scratch: false,
        ambiguous_reason,
    })
}

fn match_d3_home(name_lower: &str, is_dir: bool, min_age_secs: u64) -> Option<EvalSpec> {
    if is_dir {
        let is_home_scratch_dir = name_lower.starts_with("_bazel_")
            || name_lower.starts_with("cleanup-")
            || name_lower == "ego-shots"
            || name_lower.starts_with("handoff-")
            || name_lower.starts_with("edge-p1-")
            || name_lower == "wt";
        if is_home_scratch_dir {
            return Some(EvalSpec {
                detector: Detector::D3LooseRootProbes,
                threshold_secs: min_age_secs,
                is_root_file: false,
                is_temp_scratch: false,
                ambiguous_reason: None,
            });
        }
        return None;
    }

    let is_home_scratch_file = (name_lower.starts_with("ego_") && name_lower.ends_with(".mjs"))
        || name_lower.ends_with(".log")
        || name_lower == "clean-dry.txt"
        || name_lower.ends_with(".patch")
        || name_lower.ends_with(".diff")
        || name_lower.starts_with(".claude.json.bak")
        || name_lower.starts_with(".claude.json.backup")
        || name_lower.ends_with(".tmp");

    if is_home_scratch_file {
        return Some(EvalSpec {
            detector: Detector::D3LooseRootProbes,
            threshold_secs: min_age_secs,
            is_root_file: false,
            is_temp_scratch: false,
            ambiguous_reason: None,
        });
    }
    None
}

fn match_d3_projects(name_lower: &str, is_dir: bool, min_age_secs: u64) -> Option<EvalSpec> {
    if is_dir {
        if name_lower == "kilop-work" {
            return Some(EvalSpec {
                detector: Detector::D4WorktreeAndUatSandboxes,
                threshold_secs: min_age_secs,
                is_root_file: false,
                is_temp_scratch: false,
                ambiguous_reason: None,
            });
        }
        let is_proj_scratch_dir = name_lower.starts_with("_rescue-")
            || name_lower == "ego-g"
            || (name_lower.starts_with("ego-g")
                && name_lower.len() > 5
                && name_lower[5..].chars().all(|c| c.is_ascii_digit()));
        if is_proj_scratch_dir {
            return Some(EvalSpec {
                detector: Detector::D3LooseRootProbes,
                threshold_secs: min_age_secs,
                is_root_file: false,
                is_temp_scratch: false,
                ambiguous_reason: None,
            });
        }
        return None;
    }

    let is_proj_scratch_file = (name_lower.starts_with("rel") && name_lower.contains("-ci."))
        || is_digits_prefix_log(name_lower, "rel")
        || is_digits_prefix_log(name_lower, "t")
        || name_lower == "tc.log"
        || (name_lower.starts_with("tmp_") && name_lower.ends_with(".diff"))
        || (name_lower.starts_with("review-mr") && name_lower.ends_with(".diff"))
        || (name_lower.starts_with("rv_") && name_lower.ends_with(".diff"))
        || name_lower.ends_with(".diff")
        || name_lower.ends_with(".patch")
        || name_lower.ends_with(".tmp");

    if is_proj_scratch_file {
        return Some(EvalSpec {
            detector: Detector::D3LooseRootProbes,
            threshold_secs: min_age_secs,
            is_root_file: false,
            is_temp_scratch: false,
            ambiguous_reason: None,
        });
    }

    if name_lower.ends_with(".html") || name_lower.ends_with(".log") {
        return Some(EvalSpec {
            detector: Detector::D3LooseRootProbes,
            threshold_secs: min_age_secs,
            is_root_file: false,
            is_temp_scratch: false,
            ambiguous_reason: Some("ambiguous-project-file"),
        });
    }

    None
}

fn is_d4_pool_subdir(name_lower: &str) -> bool {
    matches!(name_lower, "kilop-wt" | "wt" | "test-bot")
}

fn scan_d4_pool(
    pool_dir: &Path,
    detector: Detector,
    opts: &ScanOptions,
    now: SystemTime,
    live_paths: &[PathBuf],
    seen: &mut BTreeSet<String>,
    items: &mut Vec<CandidateItem>,
) {
    if matches!(is_reparse_or_symlink(pool_dir), Ok(true) | Err(_)) {
        return;
    }
    let Ok(rd) = fs::read_dir(pool_dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let child = entry.path();
        let key = normalize_path_key(&child);
        if !seen.insert(key) {
            continue;
        }
        let Ok(md) = fs::symlink_metadata(&child) else {
            continue;
        };
        let name_lower = entry.file_name().to_string_lossy().to_lowercase();
        if !md.is_dir() {
            let scratch_file = name_lower.ends_with(".log")
                || name_lower.ends_with(".diff")
                || name_lower.ends_with(".patch")
                || name_lower.ends_with(".txt")
                || name_lower.ends_with(".md")
                || name_lower.ends_with(".cjs")
                || name_lower.ends_with(".mjs")
                || name_lower.ends_with(".js")
                || name_lower.ends_with(".ps1")
                || name_lower.ends_with(".sh")
                || name_lower.ends_with(".tmp")
                || name_lower.ends_with(".json")
                || name_lower.contains(".bak")
                || name_lower.ends_with(".out")
                || name_lower.ends_with(".base")
                || name_lower.ends_with(".mine")
                || name_lower.ends_with(".add")
                || name_lower.ends_with(".feat")
                || name_lower.ends_with(".new")
                || name_lower.starts_with("ktmp.");
            if !scratch_file {
                continue;
            }
        }
        let spec = EvalSpec {
            detector,
            threshold_secs: opts.min_age_secs,
            is_root_file: false,
            is_temp_scratch: false,
            ambiguous_reason: None,
        };
        items.push(evaluate_candidate(
            &child,
            &spec,
            now,
            live_paths,
            &opts.cache_dir,
            opts.check_gh_pr_merged,
            true,
        ));
    }
}

fn scan_root_dir(
    root: &Path,
    roles: RootRoles,
    opts: &ScanOptions,
    now: SystemTime,
    live_paths: &[PathBuf],
    seen: &mut BTreeSet<String>,
    items: &mut Vec<CandidateItem>,
) {
    if !root.exists() {
        return;
    }
    if matches!(has_reparse_ancestor(root), Ok(true))
        || matches!(is_reparse_or_symlink(root), Ok(true))
    {
        return;
    }

    if roles.worktree_pool {
        let pool_name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let det = if pool_name == "test-bot" {
            Detector::D6UatSandboxLitter
        } else {
            Detector::D4WorktreeAndUatSandboxes
        };
        scan_d4_pool(root, det, opts, now, live_paths, seen, items);
        return;
    }

    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let child = entry.path();
        let Ok(md) = fs::symlink_metadata(&child) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let name_lower = name.to_lowercase();
        let is_dir = md.is_dir();

        if roles.ego {
            if is_dir {
                let key = normalize_path_key(&child);
                if seen.insert(key) {
                    let spec = EvalSpec {
                        detector: Detector::D5AgedBrowserScratch,
                        threshold_secs: opts.ego_age_secs,
                        is_root_file: false,
                        is_temp_scratch: false,
                        ambiguous_reason: None,
                    };
                    items.push(evaluate_candidate(
                        &child,
                        &spec,
                        now,
                        live_paths,
                        &opts.cache_dir,
                        opts.check_gh_pr_merged,
                        true,
                    ));
                }
            }
            continue;
        }

        if roles.projects && is_dir && is_d4_pool_subdir(&name_lower) {
            let det = if name_lower == "test-bot" {
                Detector::D6UatSandboxLitter
            } else {
                Detector::D4WorktreeAndUatSandboxes
            };
            scan_d4_pool(&child, det, opts, now, live_paths, seen, items);
            continue;
        }

        if roles.drive_root && is_dir && name_lower == "wt" {
            continue;
        }

        let spec = if is_d1_shell_bug(&name, &name_lower, is_dir, roles) {
            Some(EvalSpec {
                detector: Detector::D1WindowsShellBugs,
                threshold_secs: opts.min_age_secs,
                is_root_file: roles.drive_root && !is_dir,
                is_temp_scratch: false,
                ambiguous_reason: None,
            })
        } else if let Some(use_e2e) = is_d6_uat_litter(&name_lower, is_dir, roles) {
            let threshold = if use_e2e == 1 {
                opts.e2e_age_secs
            } else {
                opts.min_age_secs
            };
            Some(EvalSpec {
                detector: Detector::D6UatSandboxLitter,
                threshold_secs: threshold,
                is_root_file: roles.drive_root && !is_dir,
                is_temp_scratch: roles.temp,
                ambiguous_reason: None,
            })
        } else if is_d2_sprawl(&name_lower, is_dir, roles) {
            let threshold = if roles.temp {
                opts.temp_age_secs
            } else {
                opts.min_age_secs
            };
            Some(EvalSpec {
                detector: Detector::D2MkdtempAndE2eSprawl,
                threshold_secs: threshold,
                is_root_file: false,
                is_temp_scratch: roles.temp,
                ambiguous_reason: None,
            })
        } else if roles.drive_root {
            match_d3_drive_root(&name_lower, is_dir, opts.min_age_secs).or_else(|| {
                if roles.home {
                    match_d3_home(&name_lower, is_dir, opts.min_age_secs)
                } else {
                    None
                }
            })
        } else if roles.home {
            match_d3_home(&name_lower, is_dir, opts.min_age_secs).or_else(|| {
                if roles.projects {
                    match_d3_projects(&name_lower, is_dir, opts.min_age_secs)
                } else {
                    None
                }
            })
        } else if roles.projects {
            match_d3_projects(&name_lower, is_dir, opts.min_age_secs)
        } else {
            None
        };

        if let Some(sp) = spec {
            let key = normalize_path_key(&child);
            if seen.insert(key) {
                items.push(evaluate_candidate(
                    &child,
                    &sp,
                    now,
                    live_paths,
                    &opts.cache_dir,
                    opts.check_gh_pr_merged,
                    true,
                ));
            }
        }
    }
}

fn summarize_items(items: &[CandidateItem]) -> BucketSummary {
    let mut s = BucketSummary::default();
    for it in items {
        match it.bucket {
            Bucket::Safe => {
                s.safe_count += 1;
                s.safe_bytes = s.safe_bytes.saturating_add(it.size_bytes);
            }
            Bucket::Guarded => {
                s.guarded_count += 1;
                s.guarded_bytes = s.guarded_bytes.saturating_add(it.size_bytes);
            }
            Bucket::Ask => {
                s.ask_count += 1;
                s.ask_bytes = s.ask_bytes.saturating_add(it.size_bytes);
            }
        }
    }
    s
}

fn write_atomic_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
    }
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), unix_nanos_now()));
    fs::write(&tmp, content).map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
    fs::rename(&tmp, path).map_err(|e| format!("failed to replace {}: {}", path.display(), e))?;
    Ok(())
}

pub fn scan_with_options(opts: &ScanOptions) -> Result<ScanPlan, String> {
    let explicit = !opts.roots.is_empty();
    let roots = if explicit {
        dedup_paths(opts.roots.clone())
    } else {
        default_scan_roots()
    };

    let mut live_paths = if opts.check_live_sessions {
        collect_live_session_paths(true)
    } else {
        Vec::new()
    };
    live_paths.extend(opts.extra_live_paths.iter().cloned());
    let live_paths = dedup_paths(live_paths);

    let now = SystemTime::now();
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();

    for root in &roots {
        let roles = infer_root_roles(root, explicit);
        scan_root_dir(root, roles, opts, now, &live_paths, &mut seen, &mut items);
    }

    items.sort_by(|a, b| {
        a.bucket
            .cmp(&b.bucket)
            .then_with(|| a.detector.cmp(&b.detector))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
            .then_with(|| a.path.cmp(&b.path))
    });

    let summary = summarize_items(&items);
    let token = generate_token();
    let plan_path = opts
        .cache_dir
        .join("clean-plans")
        .join(format!("{}.json", token));

    let plan = ScanPlan {
        token,
        created_ts: unix_secs_now(),
        min_age_secs: opts.min_age_secs,
        temp_age_secs: opts.temp_age_secs,
        e2e_age_secs: opts.e2e_age_secs,
        ego_age_secs: opts.ego_age_secs,
        roots: roots.iter().map(|p| p.display().to_string()).collect(),
        items,
        summary,
        plan_path: plan_path.clone(),
    };

    let json_text = format!("{}\n", to_json_pretty(&plan.to_json()));
    write_atomic_file(&plan_path, &json_text)?;
    Ok(plan)
}

// ============================================================================
// Quarantine / Move / Cross-Volume Fallback / Safe Remove (Zero Symlink Follow)
// ============================================================================

fn clear_readonly_if_regular(path: &Path, md: &fs::Metadata) {
    let mut perms = md.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
}

fn safe_remove_dir_no_follow(dir: &Path) -> Result<(), String> {
    if is_reparse_or_symlink(dir)? {
        return Err(format!(
            "refusing to delete reparse-point/symlink directory {}",
            dir.display()
        ));
    }
    let rd = fs::read_dir(dir)
        .map_err(|e| format!("failed to read {}: {}", dir.display(), e))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("read_dir entry error: {}", e))?;
        let child = entry.path();
        let md = fs::symlink_metadata(&child)
            .map_err(|e| format!("stat failed {}: {}", child.display(), e))?;
        let is_reparse = {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                md.file_type().is_symlink() || (md.file_attributes() & 0x0400) != 0
            }
            #[cfg(not(windows))]
            {
                md.file_type().is_symlink()
            }
        };
        if is_reparse {
            if md.is_dir() {
                fs::remove_dir(&child).map_err(|e| {
                    format!("failed to unlink dir link {}: {}", child.display(), e)
                })?;
            } else {
                fs::remove_file(&child).map_err(|e| {
                    format!("failed to unlink file link {}: {}", child.display(), e)
                })?;
            }
        } else if md.is_dir() {
            safe_remove_dir_no_follow(&child)?;
        } else {
            clear_readonly_if_regular(&child, &md);
            fs::remove_file(&child)
                .map_err(|e| format!("failed to remove file {}: {}", child.display(), e))?;
        }
    }
    if let Ok(md) = fs::symlink_metadata(dir) {
        clear_readonly_if_regular(dir, &md);
    }
    fs::remove_dir(dir).map_err(|e| format!("failed to remove dir {}: {}", dir.display(), e))
}

fn safe_remove_path_no_follow(path: &Path, is_dir: bool) -> Result<(), String> {
    if is_reparse_or_symlink(path)? {
        return Err(format!("refusing to remove reparse-point {}", path.display()));
    }
    if is_dir {
        safe_remove_dir_no_follow(path)
    } else {
        let md = fs::symlink_metadata(path)
            .map_err(|e| format!("stat failed {}: {}", path.display(), e))?;
        clear_readonly_if_regular(path, &md);
        fs::remove_file(path)
            .map_err(|e| format!("failed to remove file {}: {}", path.display(), e))
    }
}

fn copy_verify_tree_no_reparse(src: &Path, dst: &Path) -> Result<(), String> {
    if is_reparse_or_symlink(src)? {
        return Err(format!(
            "refusing cross-volume copy of reparse-point {}",
            src.display()
        ));
    }
    let md = fs::symlink_metadata(src)
        .map_err(|e| format!("stat failed {}: {}", src.display(), e))?;
    if !md.is_dir() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
        }
        let copied = fs::copy(src, dst)
            .map_err(|e| format!("copy failed {} -> {}: {}", src.display(), dst.display(), e))?;
        if copied != md.len() {
            let _ = fs::remove_file(dst);
            return Err(format!(
                "copy length mismatch {} ({} != {})",
                src.display(),
                copied,
                md.len()
            ));
        }
        return Ok(());
    }

    let mut check_stack = vec![src.to_path_buf()];
    while let Some(cur) = check_stack.pop() {
        let rd = fs::read_dir(&cur)
            .map_err(|e| format!("read_dir failed {}: {}", cur.display(), e))?;
        for entry in rd {
            let entry = entry.map_err(|e| format!("entry error: {}", e))?;
            let p = entry.path();
            if is_reparse_or_symlink(&p)? {
                return Err(format!(
                    "cross-volume move aborted: internal reparse-point {}",
                    p.display()
                ));
            }
            if fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
                check_stack.push(p);
            }
        }
    }

    fs::create_dir_all(dst)
        .map_err(|e| format!("failed to create {}: {}", dst.display(), e))?;
    let rd = fs::read_dir(src)
        .map_err(|e| format!("read_dir failed {}: {}", src.display(), e))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("entry error: {}", e))?;
        let s_child = entry.path();
        let d_child = dst.join(entry.file_name());
        copy_verify_tree_no_reparse(&s_child, &d_child)?;
    }
    Ok(())
}

fn move_path_safely(src: &Path, dst: &Path, is_dir: bool) -> Result<(), String> {
    if is_reparse_or_symlink(src)? || has_reparse_ancestor(src)? {
        return Err(format!("reparse-point guard blocked move of {}", src.display()));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_rename_err) => {
            if let Err(e) = copy_verify_tree_no_reparse(src, dst) {
                if dst.exists() {
                    let _ = safe_remove_path_no_follow(dst, is_dir);
                }
                return Err(e);
            }
            safe_remove_path_no_follow(src, is_dir)
        }
    }
}

fn sanitize_trash_leaf(p: &Path) -> String {
    let raw = p.file_name().and_then(|s| s.to_str()).unwrap_or("item");
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out == "." || out == ".." {
        "item".to_string()
    } else {
        out
    }
}

// ============================================================================
// Apply / Undo / Purge-Trash
// ============================================================================

pub fn apply_with_options(
    cache_dir: &Path,
    token_raw: &str,
    hard: bool,
) -> Result<ApplyReport, String> {
    apply_with_live_paths(cache_dir, token_raw, hard, true, &[])
}

pub fn apply_with_live_paths(
    cache_dir: &Path,
    token_raw: &str,
    hard: bool,
    check_live_sessions: bool,
    extra_live_paths: &[PathBuf],
) -> Result<ApplyReport, String> {
    let token = validate_token(token_raw)?;
    let plan_path = cache_dir
        .join("clean-plans")
        .join(format!("{}.json", token));
    if !plan_path.is_file() {
        return Err(format!(
            "plan token '{}' not found at {}",
            token,
            plan_path.display()
        ));
    }
    let raw = fs::read_to_string(&plan_path)
        .map_err(|e| format!("failed to read {}: {}", plan_path.display(), e))?;
    let val = parse_json(&raw)
        .map_err(|e| format!("corrupt plan JSON {}: {}", plan_path.display(), e))?;
    let plan = ScanPlan::from_json(&val, plan_path)?;

    let safe_items: Vec<&CandidateItem> = plan
        .items
        .iter()
        .filter(|it| it.bucket == Bucket::Safe)
        .collect();

    let stamp = format_compact_utc_stamp(unix_secs_now());
    let trash_dir_name = if hard {
        format!("{}-{}-hard", stamp, token)
    } else {
        format!("{}-{}", stamp, token)
    };
    let trash_dir = cache_dir.join("trash").join(&trash_dir_name);
    let mut manifest_lines: Vec<String> = Vec::new();
    let mut report = ApplyReport {
        token: token.clone(),
        hard,
        trash_dir: if safe_items.is_empty() {
            None
        } else {
            Some(trash_dir.clone())
        },
        ..Default::default()
    };

    if safe_items.is_empty() {
        return Ok(report);
    }

    let mut live_paths = if check_live_sessions {
        collect_live_session_paths(true)
    } else {
        Vec::new()
    };
    live_paths.extend(extra_live_paths.iter().cloned());
    let live_paths = dedup_paths(live_paths);

    fs::create_dir_all(&trash_dir)
        .map_err(|e| format!("failed to create {}: {}", trash_dir.display(), e))?;

    let now = SystemTime::now();
    let mut prune_repos = BTreeSet::new();

    for (idx, item) in safe_items.iter().enumerate() {
        let orig = PathBuf::from(&item.path);
        if fs::symlink_metadata(&orig).is_err() {
            report
                .skipped_recheck
                .push((item.path.clone(), "missing".to_string()));
            continue;
        }

        // Rail 6: Fail-Closed Re-Check right before touching item (including LIVE_SESSION & patch backup)
        let need_patch = item.patch_backup.is_empty() || !Path::new(&item.patch_backup).is_file();
        let spec = EvalSpec {
            detector: item.detector,
            threshold_secs: item.threshold_secs,
            is_root_file: item.is_root_file,
            is_temp_scratch: item.is_temp_scratch,
            ambiguous_reason: None,
        };
        let recheck = evaluate_candidate(
            &orig,
            &spec,
            now,
            &live_paths,
            cache_dir,
            false,
            need_patch,
        );
        if recheck.bucket != Bucket::Safe {
            let reason = if recheck.reasons.is_empty() {
                recheck.bucket.as_str().to_string()
            } else {
                recheck.reasons.join(",")
            };
            report.skipped_recheck.push((item.path.clone(), reason));
            continue;
        }

        let patch_used = if !recheck.patch_backup.is_empty() {
            recheck.patch_backup.clone()
        } else {
            item.patch_backup.clone()
        };

        let mut trash_item_str = String::new();
        let action_res = if hard {
            safe_remove_path_no_follow(&orig, recheck.is_dir)
        } else {
            let leaf = sanitize_trash_leaf(&orig);
            let dst = trash_dir.join("items").join(format!("{:04}-{}", idx, leaf));
            trash_item_str = dst.display().to_string();
            move_path_safely(&orig, &dst, recheck.is_dir)
        };

        match action_res {
            Ok(()) => {
                report.applied_count += 1;
                report.applied_bytes = report.applied_bytes.saturating_add(recheck.size_bytes);
                if !patch_used.is_empty() {
                    report.patch_backups.push(patch_used.clone());
                }
                if recheck.is_worktree && !recheck.parent_repo.is_empty() {
                    prune_repos.insert(recheck.parent_repo.clone());
                }
                let mut m = BTreeMap::new();
                m.insert("original_path".into(), JsonValue::String(item.path.clone()));
                m.insert("trash_path".into(), JsonValue::String(trash_item_str));
                m.insert(
                    "detector".into(),
                    JsonValue::String(item.detector.as_str().to_string()),
                );
                m.insert("size_bytes".into(), JsonValue::Number(recheck.size_bytes as f64));
                m.insert("is_dir".into(), JsonValue::Bool(recheck.is_dir));
                m.insert("is_worktree".into(), JsonValue::Bool(recheck.is_worktree));
                m.insert(
                    "parent_repo".into(),
                    JsonValue::String(recheck.parent_repo.clone()),
                );
                m.insert("patch_backup".into(), JsonValue::String(patch_used));
                m.insert("hard_deleted".into(), JsonValue::Bool(hard));
                m.insert("ts".into(), JsonValue::Number(unix_secs_now() as f64));
                manifest_lines.push(to_json_compact(&JsonValue::Object(m)));
            }
            Err(e) => {
                report.errors.push((item.path.clone(), e));
            }
        }
    }

    if !manifest_lines.is_empty() {
        let manifest_path = trash_dir.join("manifest.jsonl");
        let content = format!("{}\n", manifest_lines.join("\n"));
        write_atomic_file(&manifest_path, &content)?;
    } else if report.errors.is_empty() {
        let _ = fs::remove_dir_all(&trash_dir);
        report.trash_dir = None;
    }

    for repo in prune_repos {
        let repo_path = PathBuf::from(&repo);
        if repo_path.is_dir() {
            let _ = Command::new("git")
                .args(["-C", &repo, "worktree", "prune"])
                .env("GIT_TERMINAL_PROMPT", "0")
                .output();
            report.pruned_repos.push(repo);
        }
    }

    Ok(report)
}

pub fn undo_with_options(cache_dir: &Path, token_raw: &str) -> Result<UndoReport, String> {
    let token = validate_token(token_raw)?;
    let trash_root = cache_dir.join("trash");
    if !trash_root.is_dir() {
        return Err(format!("no trash directory exists at {}", trash_root.display()));
    }

    let suffix = format!("-{}", token);
    let mut matching_dirs: Vec<PathBuf> = fs::read_dir(&trash_root)
        .map_err(|e| format!("failed to read {}: {}", trash_root.display(), e))?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() && name.ends_with(&suffix) {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    matching_dirs.sort();

    if matching_dirs.is_empty() {
        return Err(format!(
            "no quarantine trash folder found for token '{}' in {}",
            token,
            trash_root.display()
        ));
    }

    let mut report = UndoReport {
        token,
        ..Default::default()
    };

    for tdir in matching_dirs {
        let manifest_path = tdir.join("manifest.jsonl");
        if !manifest_path.is_file() {
            return Err(format!(
                "missing manifest.jsonl in quarantine folder {}",
                tdir.display()
            ));
        }
        let file = File::open(&manifest_path)
            .map_err(|e| format!("failed to open {}: {}", manifest_path.display(), e))?;
        let reader = BufReader::new(file);
        let mut dir_had_errors = false;

        for line_res in reader.lines() {
            let line = line_res.map_err(|e| format!("manifest read error: {}", e))?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val = parse_json(trimmed)
                .map_err(|e| format!("invalid manifest JSON line: {}", e))?;
            let orig_str = val
                .get_str("original_path")
                .ok_or_else(|| "manifest entry missing original_path".to_string())?
                .to_string();
            let trash_str = val.get_str("trash_path").unwrap_or("").to_string();
            let is_dir = val.get_bool("is_dir").unwrap_or(false);
            let size_bytes = val.get_u64("size_bytes").unwrap_or(0);
            let hard_deleted = val.get_bool("hard_deleted").unwrap_or(false);

            if hard_deleted || trash_str.is_empty() {
                dir_had_errors = true;
                report.errors.push((
                    orig_str,
                    "cannot undo item deleted with --hard".to_string(),
                ));
                continue;
            }

            let trash_item = PathBuf::from(&trash_str);
            let orig_path = PathBuf::from(&orig_str);

            if fs::symlink_metadata(&trash_item).is_err() {
                dir_had_errors = true;
                report.errors.push((
                    orig_str,
                    format!("quarantined payload missing at {}", trash_item.display()),
                ));
                continue;
            }

            if let Ok(existing_md) = fs::symlink_metadata(&orig_path) {
                let non_empty_desc = if existing_md.is_dir() {
                    let count = fs::read_dir(&orig_path).map(|rd| rd.count()).unwrap_or(1);
                    if count > 0 {
                        "non-empty directory"
                    } else {
                        "directory"
                    }
                } else {
                    "file"
                };
                dir_had_errors = true;
                report.errors.push((
                    orig_str,
                    format!(
                        "refusing to overwrite unexpected existing {} at target path",
                        non_empty_desc
                    ),
                ));
                continue;
            }

            if let Ok(true) = has_reparse_ancestor(&orig_path) {
                dir_had_errors = true;
                report.errors.push((
                    orig_str,
                    "reparse-point ancestor detected at restore destination".to_string(),
                ));
                continue;
            }

            match move_path_safely(&trash_item, &orig_path, is_dir) {
                Ok(()) => {
                    report.restored_count += 1;
                    report.restored_bytes = report.restored_bytes.saturating_add(size_bytes);
                }
                Err(e) => {
                    dir_had_errors = true;
                    report.errors.push((orig_str, e));
                }
            }
        }

        if !dir_had_errors {
            let _ = fs::remove_dir_all(&tdir);
        }
    }

    if !report.errors.is_empty() {
        let msgs: Vec<String> = report
            .errors
            .iter()
            .map(|(p, e)| format!("{}: {}", p, e))
            .collect();
        return Err(format!(
            "undo encountered {} error(s) (restored {} item(s)):\n  - {}",
            report.errors.len(),
            report.restored_count,
            msgs.join("\n  - ")
        ));
    }

    Ok(report)
}

pub fn purge_trash_with_options(
    cache_dir: &Path,
    older_than_secs: u64,
) -> Result<PurgeReport, String> {
    let trash_root = cache_dir.join("trash");
    let mut report = PurgeReport::default();
    if !trash_root.is_dir() {
        return Ok(report);
    }
    if matches!(is_reparse_or_symlink(&trash_root), Ok(true) | Err(_))
        || matches!(has_reparse_ancestor(&trash_root), Ok(true))
    {
        return Err(format!(
            "refusing to purge through reparse-point {}",
            trash_root.display()
        ));
    }

    let now = SystemTime::now();
    let rd = fs::read_dir(&trash_root)
        .map_err(|e| format!("failed to read {}: {}", trash_root.display(), e))?;
    for entry in rd.flatten() {
        let dir = entry.path();
        let Ok(md) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if !md.is_dir() {
            continue;
        }
        if matches!(is_reparse_or_symlink(&dir), Ok(true) | Err(_)) {
            report.skipped_count += 1;
            continue;
        }

        let manifest = dir.join("manifest.jsonl");
        let quarantine_time = fs::symlink_metadata(&manifest)
            .and_then(|m| m.modified())
            .or_else(|_| md.modified())
            .ok();
        let age_secs = age_from_mtime(quarantine_time, now);
        if age_secs < older_than_secs {
            report.skipped_count += 1;
            continue;
        }

        if is_path_or_descendant_locked(&dir, true, true) {
            report.skipped_count += 1;
            continue;
        }

        let stats = inspect_tree(&dir, true, true);
        match safe_remove_dir_no_follow(&dir) {
            Ok(()) => {
                report.purged_count += 1;
                report.purged_bytes = report.purged_bytes.saturating_add(stats.size_bytes);
            }
            Err(e) => {
                report.errors.push((dir.display().to_string(), e));
            }
        }
    }

    Ok(report)
}

// ============================================================================
// Stop-Hook 12h Scratch Cleanup & Proactive Anti-Litter Guard
// ============================================================================

fn has_recent_activity(dir: &Path, now: SystemTime, max_age_secs: u64) -> Result<bool, String> {
    let md = fs::symlink_metadata(dir)
        .map_err(|e| format!("stat failed {}: {}", dir.display(), e))?;
    let mtime = md.modified().map_err(|e| format!("mtime failed: {}", e))?;
    let age = now.duration_since(mtime).map(|d| d.as_secs()).unwrap_or(0);
    if age < max_age_secs {
        return Ok(true);
    }

    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let rd = fs::read_dir(&cur)
            .map_err(|e| format!("read_dir failed {}: {}", cur.display(), e))?;
        for entry in rd {
            let entry = entry.map_err(|e| format!("entry error: {}", e))?;
            let child = entry.path();
            let cmd = fs::symlink_metadata(&child)
                .map_err(|e| format!("stat failed {}: {}", child.display(), e))?;
            let mt = cmd.modified().map_err(|e| format!("mtime failed: {}", e))?;
            let c_age = now.duration_since(mt).map(|d| d.as_secs()).unwrap_or(0);
            if c_age < max_age_secs {
                return Ok(true);
            }
            let is_reparse = {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    cmd.file_type().is_symlink() || (cmd.file_attributes() & 0x0400) != 0
                }
                #[cfg(not(windows))]
                {
                    cmd.file_type().is_symlink()
                }
            };
            if is_reparse {
                return Ok(true);
            }
            if cmd.is_dir() {
                stack.push(child);
            }
        }
    }
    Ok(false)
}

#[derive(Debug, Clone, Default)]
pub struct ScratchPruneReport {
    pub removed_count: usize,
    pub removed_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ScratchStats {
    pub exists: bool,
    pub total_subdirs: usize,
    pub total_bytes: u64,
    pub older_subdirs: usize,
    pub older_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct TrashStats {
    pub exists: bool,
    pub total_folders: usize,
    pub total_bytes: u64,
    pub older_folders: usize,
    pub older_bytes: u64,
}

pub fn inspect_scratch_dir(scratch_root: &Path, older_than_secs: u64) -> ScratchStats {
    let mut out = ScratchStats::default();
    if !scratch_root.is_dir() {
        return out;
    }
    if matches!(is_reparse_or_symlink(scratch_root), Ok(true) | Err(_))
        || matches!(has_reparse_ancestor(scratch_root), Ok(true) | Err(_))
    {
        return out;
    }
    let Ok(rd) = fs::read_dir(scratch_root) else {
        return out;
    };
    out.exists = true;
    let now = SystemTime::now();
    for entry in rd.flatten() {
        let child = entry.path();
        let Ok(md) = fs::symlink_metadata(&child) else {
            continue;
        };
        if !md.is_dir() || matches!(is_reparse_or_symlink(&child), Ok(true) | Err(_)) {
            continue;
        }
        let tree = inspect_tree(&child, true, true);
        out.total_subdirs += 1;
        out.total_bytes = out.total_bytes.saturating_add(tree.size_bytes);
        if matches!(has_recent_activity(&child, now, older_than_secs), Ok(false)) {
            out.older_subdirs += 1;
            out.older_bytes = out.older_bytes.saturating_add(tree.size_bytes);
        }
    }
    out
}

pub fn inspect_trash_dir(cache_dir: &Path, older_than_secs: u64) -> TrashStats {
    let mut out = TrashStats::default();
    let trash_root = cache_dir.join("trash");
    if !trash_root.is_dir() {
        return out;
    }
    if matches!(is_reparse_or_symlink(&trash_root), Ok(true) | Err(_))
        || matches!(has_reparse_ancestor(&trash_root), Ok(true) | Err(_))
    {
        return out;
    }
    let Ok(rd) = fs::read_dir(&trash_root) else {
        return out;
    };
    out.exists = true;
    let now = SystemTime::now();
    for entry in rd.flatten() {
        let dir = entry.path();
        let Ok(md) = fs::symlink_metadata(&dir) else {
            continue;
        };
        if !md.is_dir() || matches!(is_reparse_or_symlink(&dir), Ok(true) | Err(_)) {
            continue;
        }
        let stats = inspect_tree(&dir, true, true);
        out.total_folders += 1;
        out.total_bytes = out.total_bytes.saturating_add(stats.size_bytes);
        let manifest = dir.join("manifest.jsonl");
        let qtime = fs::symlink_metadata(&manifest)
            .and_then(|m| m.modified())
            .or_else(|_| md.modified())
            .ok();
        if age_from_mtime(qtime, now) >= older_than_secs {
            out.older_folders += 1;
            out.older_bytes = out.older_bytes.saturating_add(stats.size_bytes);
        }
    }
    out
}

pub fn cleanup_scratch_12h(scratch_root: &Path) {
    let _ = cleanup_scratch_older_than_report(scratch_root, SCRATCH_STOP_MAX_AGE_SECS);
}

#[allow(dead_code)]
pub fn cleanup_scratch_older_than(scratch_root: &Path, max_age_secs: u64) -> usize {
    cleanup_scratch_older_than_report(scratch_root, max_age_secs).removed_count
}

pub fn cleanup_scratch_older_than_report(
    scratch_root: &Path,
    max_age_secs: u64,
) -> ScratchPruneReport {
    let mut report = ScratchPruneReport::default();
    if !scratch_root.exists() {
        return report;
    }
    let Ok(root_md) = fs::symlink_metadata(scratch_root) else {
        return report;
    };
    if !root_md.is_dir() {
        return report;
    }
    if matches!(is_reparse_or_symlink(scratch_root), Ok(true) | Err(_))
        || matches!(has_reparse_ancestor(scratch_root), Ok(true) | Err(_))
    {
        return report;
    }
    let Ok(canon_root) = fs::canonicalize(scratch_root) else {
        return report;
    };
    let Ok(rd) = fs::read_dir(scratch_root) else {
        return report;
    };

    let now = SystemTime::now();
    for entry in rd.flatten() {
        let child = entry.path();
        let Ok(md) = fs::symlink_metadata(&child) else {
            continue;
        };
        if !md.is_dir() {
            continue;
        }
        if matches!(is_reparse_or_symlink(&child), Ok(true) | Err(_)) {
            continue;
        }
        let Ok(canon_child) = fs::canonicalize(&child) else {
            continue;
        };
        if canon_child.parent() != Some(canon_root.as_path()) {
            continue;
        }
        match has_recent_activity(&child, now, max_age_secs) {
            Ok(false) => {}
            _ => continue,
        }
        if is_path_or_descendant_locked(&child, true, true) {
            continue;
        }
        let sz = inspect_tree(&child, true, true).size_bytes;
        if safe_remove_dir_no_follow(&child).is_ok() {
            report.removed_count += 1;
            report.removed_bytes = report.removed_bytes.saturating_add(sz);
        }
    }
    report
}

fn is_proactive_litter_match(
    name: &str,
    name_lower: &str,
    is_dir: bool,
    kind: &str,
) -> bool {
    match kind {
        "drive_root" => {
            if is_dir {
                matches!(name_lower, "c" | "admin" | "nope")
                    || (name_lower.starts_with("tmp") && name_lower != "tmp_godot")
            } else {
                name_lower.ends_with(".tmp")
                    || (name_lower.starts_with("tmp")
                        && (name_lower.ends_with(".cjs")
                            || name_lower.ends_with(".mjs")
                            || name_lower.ends_with(".js")
                            || name_lower.ends_with(".ps1")
                            || name_lower.ends_with(".sh")
                            || name_lower.ends_with(".txt")
                            || name_lower.ends_with(".log")))
            }
        }
        "home" => {
            name_lower == ".null"
                || (!is_dir && name.starts_with("-1."))
                || (!is_dir && name_lower.starts_with("ego_t") && name_lower.ends_with(".mjs"))
                || (!is_dir && (name_lower.ends_with(".diff") || name_lower.ends_with(".patch")))
        }
        "projects" => {
            if is_dir {
                matches!(name_lower, "admin" | ".mumunx")
            } else {
                (name_lower.starts_with("tmp_") && name_lower.ends_with(".diff"))
                    || (name_lower.starts_with("review-mr") && name_lower.ends_with(".diff"))
                    || (name_lower.starts_with("rv_") && name_lower.ends_with(".diff"))
                    || is_digits_prefix_log(name_lower, "t")
            }
        }
        _ => false,
    }
}

/// Proactive Anti-Litter Guard for `PostInvocation` / `Stop`:
/// Auto-quarantines newly dropped (`age <= 15m`) non-`BAN`/non-git litter probes directly at
/// drive root (`C:\`), home (`~`), or `Projects` into `~/.cache/oh-my-agy/trash/` with `manifest.jsonl`.
pub fn enforce_proactive_anti_litter(
    roots: &AntiLitterRoots,
    cache_dir: &Path,
    live_paths: &[PathBuf],
    recent_window_secs: u64,
) -> AntiLitterReport {
    let mut candidates: Vec<(PathBuf, bool, u64, Detector)> = Vec::new();
    let now = SystemTime::now();

    let scopes = [
        (&roots.drive_root, "drive_root", Detector::D3LooseRootProbes),
        (&roots.home, "home", Detector::D1WindowsShellBugs),
        (&roots.projects, "projects", Detector::D3LooseRootProbes),
    ];

    for (root_opt, kind, det) in scopes {
        let Some(root) = root_opt else {
            continue;
        };
        if !root.is_dir()
            || matches!(has_reparse_ancestor(root), Ok(true) | Err(_))
            || matches!(is_reparse_or_symlink(root), Ok(true) | Err(_))
        {
            continue;
        }
        let Ok(rd) = fs::read_dir(root) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(md) = fs::symlink_metadata(&p) else {
                continue;
            };
            let is_reparse = {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    md.file_type().is_symlink() || (md.file_attributes() & 0x0400) != 0
                }
                #[cfg(not(windows))]
                {
                    md.file_type().is_symlink()
                }
            };
            if is_reparse {
                continue;
            }
            let is_dir = md.is_dir();
            let name = entry.file_name().to_string_lossy().to_string();
            let name_lower = name.to_lowercase();
            if !is_proactive_litter_match(&name, &name_lower, is_dir, kind) {
                continue;
            }
            if is_dir && p.join(".git").exists() {
                continue;
            }
            if matches_live_session(&p, live_paths) {
                continue;
            }
            let is_root_file = kind == "drive_root" && !is_dir;
            let tree = inspect_tree(&p, is_dir, false);
            if tree.has_git_subdir
                || tree.has_unreadable_entry
                || check_ban_denylist(&p, is_dir, is_root_file, false, tree.contains_banned_secret_or_db)
            {
                continue;
            }
            let age = age_from_mtime(tree.latest_mtime, now);
            if age > recent_window_secs {
                continue;
            }
            if is_dir && tree.size_bytes >= ASK_HUGE_DIR_BYTES {
                continue;
            }
            if is_path_or_descendant_locked(&p, is_dir, true) {
                continue;
            }
            candidates.push((p, is_dir, tree.size_bytes, det));
        }
    }

    if candidates.is_empty() {
        return AntiLitterReport::default();
    }

    let token = generate_token();
    let stamp = format_compact_utc_stamp(unix_secs_now());
    let trash_dir = cache_dir.join("trash").join(format!("{}-{}", stamp, token));
    if fs::create_dir_all(&trash_dir).is_err() {
        return AntiLitterReport::default();
    }

    let mut manifest_lines = Vec::new();
    let mut quarantined = Vec::new();
    for (idx, (orig, is_dir, size_bytes, det)) in candidates.into_iter().enumerate() {
        let leaf = sanitize_trash_leaf(&orig);
        let dst = trash_dir.join("items").join(format!("{:04}-{}", idx, leaf));
        if move_path_safely(&orig, &dst, is_dir).is_ok() {
            let orig_str = orig.display().to_string();
            let mut m = BTreeMap::new();
            m.insert("original_path".into(), JsonValue::String(orig_str.clone()));
            m.insert("trash_path".into(), JsonValue::String(dst.display().to_string()));
            m.insert("detector".into(), JsonValue::String(det.as_str().to_string()));
            m.insert("size_bytes".into(), JsonValue::Number(size_bytes as f64));
            m.insert("is_dir".into(), JsonValue::Bool(is_dir));
            m.insert("is_worktree".into(), JsonValue::Bool(false));
            m.insert("parent_repo".into(), JsonValue::String(String::new()));
            m.insert("patch_backup".into(), JsonValue::String(String::new()));
            m.insert("hard_deleted".into(), JsonValue::Bool(false));
            m.insert("anti_litter".into(), JsonValue::Bool(true));
            m.insert("ts".into(), JsonValue::Number(unix_secs_now() as f64));
            manifest_lines.push(to_json_compact(&JsonValue::Object(m)));
            quarantined.push(orig_str);
        }
    }

    if manifest_lines.is_empty() {
        let _ = fs::remove_dir_all(&trash_dir);
        return AntiLitterReport::default();
    }

    let _ = write_atomic_file(
        &trash_dir.join("manifest.jsonl"),
        &format!("{}\n", manifest_lines.join("\n")),
    );

    AntiLitterReport {
        token,
        quarantined,
    }
}

// ============================================================================
// Rendering (Markdown & JSON)
// ============================================================================

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|")
}

pub fn render_scan_plan(plan: &ScanPlan, format: OutputFormat) -> String {
    if format == OutputFormat::Json {
        return to_json_pretty(&plan.to_json());
    }

    let mut out = String::new();
    let total_count =
        plan.summary.safe_count + plan.summary.guarded_count + plan.summary.ask_count;
    let total_bytes =
        plan.summary.safe_bytes + plan.summary.guarded_bytes + plan.summary.ask_bytes;

    out.push_str(&format!(
        "## 🧹 oh-my-agy Clean Scan (Dry-Run) — Token `{}`\n\n",
        plan.token
    ));
    out.push_str(&format!(
        "- **Plan File**: `{}`\n",
        plan.plan_path.display()
    ));
    out.push_str(&format!(
        "- **Thresholds**: `--min-age {}` · `--temp-age {}` · `--e2e-age {}` · `--ego-age {}`\n",
        format_age(plan.min_age_secs),
        format_age(plan.temp_age_secs),
        format_age(plan.e2e_age_secs),
        format_age(plan.ego_age_secs)
    ));
    out.push_str(&format!(
        "- **Roots**: {}\n\n",
        plan.roots
            .iter()
            .map(|r| format!("`{}`", r))
            .collect::<Vec<_>>()
            .join(", ")
    ));

    out.push_str("### 📊 Summary\n\n");
    out.push_str("| Bucket | Items | Total Size | Policy |\n");
    out.push_str("| :--- | ---: | ---: | :--- |\n");
    out.push_str(&format!(
        "| **SAFE** | {} | {} | Eligible for quarantine via `oh-my-agy clean apply --token {}` |\n",
        plan.summary.safe_count,
        format_bytes(plan.summary.safe_bytes),
        plan.token
    ));
    out.push_str(&format!(
        "| **GUARDED** | {} | {} | Blocked by safety rails (never modified) |\n",
        plan.summary.guarded_count,
        format_bytes(plan.summary.guarded_bytes)
    ));
    out.push_str(&format!(
        "| **ASK** | {} | {} | Huge (`>= 500 MiB`) or ambiguous — requires explicit user confirmation |\n",
        plan.summary.ask_count,
        format_bytes(plan.summary.ask_bytes)
    ));
    out.push_str(&format!(
        "| **TOTAL** | {} | {} | Dry-run only (0 bytes modified) |\n",
        total_count,
        format_bytes(total_bytes)
    ));

    for (bucket, title) in [
        (Bucket::Safe, "### ✅ SAFE Items (Quarantine-Eligible)"),
        (Bucket::Ask, "### ❓ ASK Items (Needs Explicit Confirmation)"),
        (Bucket::Guarded, "### 🛡️ GUARDED Items (Protected by Rails)"),
    ] {
        let rows: Vec<&CandidateItem> = plan.items.iter().filter(|i| i.bucket == bucket).collect();
        if rows.is_empty() {
            continue;
        }
        out.push_str(&format!("\n{} ({})\n\n", title, rows.len()));
        out.push_str("| Detector | Path | Kind | Size | Age | Reasons |\n");
        out.push_str("| :--- | :--- | :--- | ---: | ---: | :--- |\n");
        for it in rows {
            let kind = if it.reasons.iter().any(|r| r == "reparse-point") {
                "reparse"
            } else if it.is_worktree {
                "worktree"
            } else if it.is_dir {
                "dir"
            } else {
                "file"
            };
            let reason_txt = if it.reasons.is_empty() {
                if !it.patch_backup.is_empty() {
                    format!("patch-backed-up: {}", it.patch_backup)
                } else {
                    "-".to_string()
                }
            } else {
                it.reasons.join(", ")
            };
            out.push_str(&format!(
                "| `{}` | `{}` | {} | {} | {} | {} |\n",
                it.detector.as_str(),
                md_escape(&it.path),
                kind,
                format_bytes(it.size_bytes),
                format_age(it.age_secs),
                md_escape(&reason_txt)
            ));
        }
    }

    out.push_str("\n### Next Steps\n\n");
    out.push_str(&format!(
        "- Quarantine `SAFE` items: `oh-my-agy clean apply --token {}`\n",
        plan.token
    ));
    out.push_str(&format!(
        "- Rollback after apply: `oh-my-agy clean undo {}`\n",
        plan.token
    ));
    out.push_str("- Purge trash older than 7d: `oh-my-agy clean purge-trash --older-than 7d`\n");
    out
}

// ============================================================================
// CLI Entrypoint (`oh-my-agy clean` / `gc`)
// ============================================================================

fn print_clean_help() {
    println!(
        r#"oh-my-agy clean (alias: `gc`) — Fail-Closed Workspace & Scratch Cleaner

USAGE:
  oh-my-agy clean <SUBCOMMAND> [OPTIONS]

SUBCOMMANDS:
  scan [options]                 Dry-run scan across D1..D6 detectors and persist plan token
                                 Options: --roots <p1,p2>  --min-age <24h>  --temp-age <6h>
                                          --e2e-age <1h>   --ego-age <7d>   --markdown | --json
  apply --token <8hex> [--hard]  Quarantine SAFE items from plan (or delete with --hard)
                                 Re-verifies all safety rails + LIVE_SESSION before touching disk
  undo <token>                   Restore quarantined items from manifest.jsonl back to original paths
  purge-trash [--older-than 7d]  Delete quarantine folders in ~/.cache/oh-my-agy/trash/ older than threshold
"#
    );
}

pub fn cmd_clean(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_clean_help();
        return 0;
    }

    let sub = args[0].as_str();
    let rest = &args[1..];
    let cache_dir = default_cache_dir();

    match sub {
        "scan" => {
            let mut opts = ScanOptions {
                cache_dir,
                ..Default::default()
            };
            let mut format = OutputFormat::Markdown;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--roots" => {
                        let Some(val) = rest.get(i + 1) else {
                            eprintln!("error: --roots requires comma/semicolon-separated paths");
                            return 2;
                        };
                        for part in val.split([',', ';']) {
                            let trimmed = part.trim();
                            if !trimmed.is_empty() {
                                opts.roots.push(normalize_root_arg(trimmed));
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "--min-age" => {
                        let Some(val) = rest.get(i + 1) else {
                            eprintln!("error: --min-age requires duration (e.g. 24h)");
                            return 2;
                        };
                        match parse_duration_secs(val) {
                            Ok(s) => opts.min_age_secs = s,
                            Err(e) => {
                                eprintln!("error: {}", e);
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "--temp-age" => {
                        let Some(val) = rest.get(i + 1) else {
                            eprintln!("error: --temp-age requires duration (e.g. 6h)");
                            return 2;
                        };
                        match parse_duration_secs(val) {
                            Ok(s) => opts.temp_age_secs = s,
                            Err(e) => {
                                eprintln!("error: {}", e);
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "--e2e-age" => {
                        let Some(val) = rest.get(i + 1) else {
                            eprintln!("error: --e2e-age requires duration (e.g. 1h)");
                            return 2;
                        };
                        match parse_duration_secs(val) {
                            Ok(s) => opts.e2e_age_secs = s,
                            Err(e) => {
                                eprintln!("error: {}", e);
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "--ego-age" => {
                        let Some(val) = rest.get(i + 1) else {
                            eprintln!("error: --ego-age requires duration (e.g. 7d)");
                            return 2;
                        };
                        match parse_duration_secs(val) {
                            Ok(s) => opts.ego_age_secs = s,
                            Err(e) => {
                                eprintln!("error: {}", e);
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "--json" => format = OutputFormat::Json,
                    "--markdown" | "--md" => format = OutputFormat::Markdown,
                    "-h" | "--help" => {
                        print_clean_help();
                        return 0;
                    }
                    other => {
                        eprintln!("error: unknown clean scan flag '{}'", other);
                        return 2;
                    }
                }
                i += 1;
            }
            match scan_with_options(&opts) {
                Ok(plan) => {
                    let _ = writeln!(io::stdout(), "{}", render_scan_plan(&plan, format));
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        "apply" => {
            let mut token: Option<String> = None;
            let mut hard = false;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--token" => {
                        let Some(v) = rest.get(i + 1) else {
                            eprintln!("error: --token requires an 8-hex plan token");
                            return 2;
                        };
                        token = Some(v.clone());
                        i += 2;
                        continue;
                    }
                    "--hard" => hard = true,
                    "-h" | "--help" => {
                        print_clean_help();
                        return 0;
                    }
                    other => {
                        eprintln!("error: unknown clean apply flag '{}'", other);
                        return 2;
                    }
                }
                i += 1;
            }
            let Some(tok) = token else {
                eprintln!(
                    "error: `oh-my-agy clean apply` requires `--token <8hex>` from `clean scan`"
                );
                return 2;
            };
            match apply_with_options(&cache_dir, &tok, hard) {
                Ok(rep) => {
                    let verb = if rep.hard {
                        "Deleted (--hard)"
                    } else {
                        "Quarantined"
                    };
                    println!(
                        "✓ {} {} SAFE item(s) ({}) for token `{}`",
                        verb,
                        rep.applied_count,
                        format_bytes(rep.applied_bytes),
                        rep.token
                    );
                    if let Some(tdir) = &rep.trash_dir {
                        println!("  Trash         : {}", tdir.display());
                    }
                    if !rep.patch_backups.is_empty() {
                        println!("  Patch backups : {}", rep.patch_backups.join(", "));
                    }
                    if !rep.pruned_repos.is_empty() {
                        println!("  Worktree prune: {}", rep.pruned_repos.join(", "));
                    }
                    if !rep.skipped_recheck.is_empty() {
                        println!("  SKIPPED_RECHECK ({}):", rep.skipped_recheck.len());
                        for (p, r) in &rep.skipped_recheck {
                            println!("    - {} ({})", p, r);
                        }
                    }
                    if !rep.errors.is_empty() {
                        eprintln!("  Errors ({}):", rep.errors.len());
                        for (p, e) in &rep.errors {
                            eprintln!("    - {}: {}", p, e);
                        }
                        return 1;
                    }
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        "undo" => {
            let mut token: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--token" => {
                        let Some(v) = rest.get(i + 1) else {
                            eprintln!("error: --token requires a plan token");
                            return 2;
                        };
                        token = Some(v.clone());
                        i += 2;
                        continue;
                    }
                    "-h" | "--help" => {
                        print_clean_help();
                        return 0;
                    }
                    s if !s.starts_with('-') && token.is_none() => {
                        token = Some(s.to_string());
                    }
                    other => {
                        eprintln!("error: unexpected clean undo argument '{}'", other);
                        return 2;
                    }
                }
                i += 1;
            }
            let Some(tok) = token else {
                eprintln!("error: usage: oh-my-agy clean undo <token>");
                return 2;
            };
            match undo_with_options(&cache_dir, &tok) {
                Ok(rep) => {
                    println!(
                        "✓ Restored {} item(s) ({}) from token `{}`",
                        rep.restored_count,
                        format_bytes(rep.restored_bytes),
                        rep.token
                    );
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        "purge-trash" => {
            let mut older_than = DEFAULT_PURGE_AGE_SECS;
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--older-than" => {
                        let Some(v) = rest.get(i + 1) else {
                            eprintln!("error: --older-than requires a duration (e.g. 7d)");
                            return 2;
                        };
                        match parse_duration_secs(v) {
                            Ok(s) => older_than = s,
                            Err(e) => {
                                eprintln!("error: {}", e);
                                return 2;
                            }
                        }
                        i += 2;
                        continue;
                    }
                    "-h" | "--help" => {
                        print_clean_help();
                        return 0;
                    }
                    other => {
                        eprintln!("error: unknown purge-trash flag '{}'", other);
                        return 2;
                    }
                }
            }
            match purge_trash_with_options(&cache_dir, older_than) {
                Ok(rep) => {
                    println!(
                        "✓ Purged {} quarantine folder(s) ({}, skipped {})",
                        rep.purged_count,
                        format_bytes(rep.purged_bytes),
                        rep.skipped_count
                    );
                    if !rep.errors.is_empty() {
                        for (p, e) in &rep.errors {
                            eprintln!("  error: {}: {}", p, e);
                        }
                        return 1;
                    }
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        other => {
            eprintln!(
                "error: unknown clean subcommand '{}' (expected scan|apply|undo|purge-trash)",
                other
            );
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn make_temp_sandbox(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("oma-clean-test-{}-{}", name, unix_nanos_now()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn backdate_file(path: &Path, hours_ago: u64) {
        let target_time = SystemTime::now() - Duration::from_secs(hours_ago * 3600);
        let f = OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(target_time).unwrap();
    }

    fn backdate_dir_tree(path: &Path, hours_ago: u64) {
        let target_time = SystemTime::now() - Duration::from_secs(hours_ago * 3600);
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() {
                let p = e.path();
                if let Ok(md) = fs::symlink_metadata(&p) {
                    if !md.file_type().is_symlink() {
                        if md.is_dir() {
                            backdate_dir_tree(&p, hours_ago);
                        } else if let Ok(f) = OpenOptions::new().write(true).open(&p) {
                            let _ = f.set_modified(target_time);
                        }
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            if let Ok(f) = OpenOptions::new()
                .write(true)
                .custom_flags(0x0200_0000)
                .open(path)
            {
                let _ = f.set_modified(target_time);
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(f) = OpenOptions::new().read(true).open(path) {
                let _ = f.set_modified(target_time);
            }
        }
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} in {} failed:\nstdout: {}\nstderr: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn detectors_d1_to_d6_and_ban_dll_protection_and_roundtrip() {
        let sb = make_temp_sandbox("d1-d6");
        let cache = sb.join("cache");
        let root_c = sb.join("c_root");
        let home = sb.join("home");
        let projects = sb.join("projects");
        let wt_pool = sb.join("wt");
        let temp = sb.join("temp");
        let ego = home.join("ego");
        for d in [&root_c, &home, &projects, &wt_pool, &temp, &ego] {
            fs::create_dir_all(d).unwrap();
        }

        // D1: shell bugs
        let d1_c = root_c.join("c");
        fs::create_dir_all(&d1_c).unwrap();
        fs::write(d1_c.join("leak.txt"), "x").unwrap();
        backdate_dir_tree(&d1_c, 48);

        let d1_flag = home.join("-1.18-windows.xml");
        fs::write(&d1_flag, "<xml/>").unwrap();
        backdate_file(&d1_flag, 48);

        let d1_mumunx = projects.join(".MUMUNX");
        fs::create_dir_all(&d1_mumunx).unwrap();
        backdate_dir_tree(&d1_mumunx, 48);

        // BAN root DLLs (must NEVER be SAFE)
        let dll1 = root_c.join("appverifUI.dll");
        let dll2 = root_c.join("vfcompat.dll");
        fs::write(&dll1, b"MZ").unwrap();
        fs::write(&dll2, b"MZ").unwrap();
        backdate_file(&dll1, 200);
        backdate_file(&dll2, 200);

        // Protected primary workspace repos in projects
        let kilop_dir = projects.join("kilop");
        fs::create_dir_all(kilop_dir.join(".git")).unwrap();
        fs::write(kilop_dir.join("Cargo.toml"), "[package]").unwrap();
        backdate_dir_tree(&kilop_dir, 200);

        let kilop_work = projects.join("kilop-work");
        fs::create_dir_all(&kilop_work).unwrap();
        fs::write(kilop_work.join(".git"), "gitdir: ../kilop/.git/worktrees/w").unwrap();
        backdate_dir_tree(&kilop_work, 200);

        // D2: mkdtemp & e2e sprawl
        let d2_fresh = temp.join("playwright-fresh");
        fs::create_dir_all(&d2_fresh).unwrap();
        fs::write(d2_fresh.join("trace.zip"), "fresh").unwrap();

        // D6: UAT sandbox litter (`kilop-e2e-*` > 1h default, `pwqa`, `test-bot/*`)
        let d6_e2e_old = temp.join("kilop-e2e-2h");
        fs::create_dir_all(&d6_e2e_old).unwrap();
        fs::write(d6_e2e_old.join("out.log"), "e2e").unwrap();
        backdate_dir_tree(&d6_e2e_old, 2);

        let d6_pwqa = home.join("pwqa");
        fs::create_dir_all(&d6_pwqa).unwrap();
        fs::write(d6_pwqa.join("trace.txt"), "pw").unwrap();
        backdate_dir_tree(&d6_pwqa, 48);

        let test_bot = projects.join("test-bot");
        let d6_tb = test_bot.join("todo-uat");
        fs::create_dir_all(&d6_tb).unwrap();
        fs::write(d6_tb.join("done.log"), "uat").unwrap();
        backdate_dir_tree(&d6_tb, 48);

        // D3: loose root probes & home probes & projects probes
        let d3_probe = root_c.join("tmp-q.cjs");
        fs::write(&d3_probe, "console.log(1);").unwrap();
        backdate_file(&d3_probe, 48);

        let d3_home_probe = home.join("ego_dl.mjs");
        fs::write(&d3_home_probe, "export {};").unwrap();
        backdate_file(&d3_home_probe, 48);

        let d3_proj_log = projects.join("rel47-ci.log");
        fs::write(&d3_proj_log, "ok").unwrap();
        backdate_file(&d3_proj_log, 48);

        // D4: non-git old sandbox in wt pool -> SAFE; locked file in wt -> GUARDED
        let d4_sandbox = wt_pool.join("old-sandbox");
        fs::create_dir_all(&d4_sandbox).unwrap();
        fs::write(d4_sandbox.join("probe.txt"), "sandbox").unwrap();
        backdate_dir_tree(&d4_sandbox, 48);

        let d4_locked = wt_pool.join("locked.log");
        fs::write(&d4_locked, "busy").unwrap();
        backdate_file(&d4_locked, 48);
        let _lock_guard = OpenOptions::new().read(true).write(true).open(&d4_locked).unwrap();

        // D5: ~/ego aged vs fresh child inside dir
        let d5_old = ego.join("old-run-20261101");
        fs::create_dir_all(&d5_old).unwrap();
        fs::write(d5_old.join("shot.png"), "png").unwrap();
        backdate_dir_tree(&d5_old, 24 * 10);

        let d5_recent_child = ego.join("status3h-active");
        fs::create_dir_all(&d5_recent_child).unwrap();
        fs::write(d5_recent_child.join("recent.png"), "new").unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let f = OpenOptions::new()
                .write(true)
                .custom_flags(0x0200_0000)
                .open(&d5_recent_child)
                .unwrap();
            let _ = f.set_modified(SystemTime::now() - Duration::from_secs(10 * 86_400));
        }

        // Ambiguous non-probe file in c_root -> ASK
        let ask_file = root_c.join("mystery.dat");
        fs::write(&ask_file, b"archive?").unwrap();
        backdate_file(&ask_file, 48);

        let opts = ScanOptions {
            roots: vec![
                root_c.clone(),
                home.clone(),
                projects.clone(),
                wt_pool.clone(),
                temp.clone(),
                ego.clone(),
            ],
            min_age_secs: 24 * 3600,
            temp_age_secs: 6 * 3600,
            e2e_age_secs: 3600,
            ego_age_secs: 7 * 86_400,
            cache_dir: cache.clone(),
            check_live_sessions: false,
            extra_live_paths: Vec::new(),
            check_gh_pr_merged: false,
        };

        let plan = scan_with_options(&opts).unwrap();
        assert!(plan.plan_path.is_file());
        assert_eq!(plan.token.len(), 8);

        let find = |p: &Path| {
            let key = normalize_path_key(p);
            plan.items
                .iter()
                .find(|it| normalize_path_key(Path::new(&it.path)) == key)
                .cloned()
        };

        assert_eq!(find(&dll1).unwrap().bucket, Bucket::Guarded);
        assert_eq!(find(&dll2).unwrap().bucket, Bucket::Guarded);
        assert!(find(&kilop_dir).is_none());
        assert_eq!(find(&kilop_work).unwrap().bucket, Bucket::Guarded);
        assert_eq!(find(&ask_file).unwrap().bucket, Bucket::Ask);

        assert_eq!(find(&d1_c).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d1_flag).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d1_mumunx).unwrap().bucket, Bucket::Safe);

        let it_e2e = find(&d6_e2e_old).unwrap();
        assert_eq!(it_e2e.detector, Detector::D6UatSandboxLitter);
        assert_eq!(it_e2e.bucket, Bucket::Safe);

        let it_pwqa = find(&d6_pwqa).unwrap();
        assert_eq!(it_pwqa.detector, Detector::D6UatSandboxLitter);
        assert_eq!(it_pwqa.bucket, Bucket::Safe);

        let it_tb = find(&d6_tb).unwrap();
        assert_eq!(it_tb.detector, Detector::D6UatSandboxLitter);
        assert_eq!(it_tb.bucket, Bucket::Safe);

        assert_eq!(find(&d2_fresh).unwrap().bucket, Bucket::Guarded);
        assert_eq!(find(&d3_probe).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d3_home_probe).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d3_proj_log).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d4_sandbox).unwrap().bucket, Bucket::Safe);
        #[cfg(windows)]
        {
            let locked_it = find(&d4_locked).unwrap();
            assert_eq!(locked_it.bucket, Bucket::Guarded);
            assert!(locked_it.reasons.contains(&"open-pid".to_string()));
        }
        assert_eq!(find(&d5_old).unwrap().bucket, Bucket::Safe);
        assert_eq!(find(&d5_recent_child).unwrap().bucket, Bucket::Guarded);

        // Apply quarantine (11 SAFE items on Windows where d4_locked is open-pid guarded; 12 on Unix)
        let expected_safe = if cfg!(windows) { 11 } else { 12 };
        let app = apply_with_live_paths(&cache, &plan.token, false, false, &[]).unwrap();
        assert_eq!(app.applied_count, expected_safe);
        assert!(app.errors.is_empty());
        assert!(!d1_c.exists());
        assert!(!d6_e2e_old.exists());
        assert!(!d6_tb.exists());
        assert!(dll1.exists());
        assert!(ask_file.exists());

        // Undo restores all applied items
        drop(_lock_guard);
        let undo = undo_with_options(&cache, &plan.token).unwrap();
        assert_eq!(undo.restored_count, expected_safe);
        assert!(d1_c.is_dir());
        assert!(d6_tb.join("done.log").is_file());

        let _ = fs::remove_dir_all(&sb);
    }

    #[test]
    fn live_session_guard_locks_omp_and_agy_workspaces_and_rechecks_on_apply() {
        let sb = make_temp_sandbox("live-session");
        let cache = sb.join("cache");
        let wt_pool = sb.join("wt");
        let live_omp_dir = wt_pool.join("omp-live-box");
        let live_agy_dir = wt_pool.join("agy-live-box");
        let free_dir = wt_pool.join("free-box");
        for d in [&live_omp_dir, &live_agy_dir, &free_dir] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("work.log"), "hi").unwrap();
            backdate_dir_tree(d, 48);
        }

        // Simulate scan when only omp-live-box & agy-live-box are live
        let opts = ScanOptions {
            roots: vec![wt_pool.clone()],
            min_age_secs: 24 * 3600,
            cache_dir: cache.clone(),
            check_live_sessions: false,
            extra_live_paths: vec![live_omp_dir.clone(), live_agy_dir.join("sub")],
            check_gh_pr_merged: false,
            ..Default::default()
        };
        let plan = scan_with_options(&opts).unwrap();
        let find = |p: &Path| {
            let key = normalize_path_key(p);
            plan.items
                .iter()
                .find(|it| normalize_path_key(Path::new(&it.path)) == key)
                .cloned()
                .unwrap()
        };

        let omp_it = find(&live_omp_dir);
        assert_eq!(omp_it.bucket, Bucket::Guarded);
        assert!(omp_it.reasons.contains(&"live-session".to_string()));

        let agy_it = find(&live_agy_dir);
        assert_eq!(agy_it.bucket, Bucket::Guarded);
        assert!(agy_it.reasons.contains(&"live-session".to_string()));

        let free_it = find(&free_dir);
        assert_eq!(free_it.bucket, Bucket::Safe);

        // Now suppose a session starts inside free_dir AFTER scan -> apply recheck MUST skip it!
        let app = apply_with_live_paths(&cache, &plan.token, false, false, &[free_dir.clone()])
            .unwrap();
        assert_eq!(app.applied_count, 0);
        assert_eq!(app.skipped_recheck.len(), 1);
        assert!(app.skipped_recheck[0].1.contains("live-session"));
        assert!(free_dir.exists());

        let _ = fs::remove_dir_all(&sb);
    }

    #[test]
    fn merged_worktree_writes_safety_patch_backup_and_squash_merge_detection() {
        let sb = make_temp_sandbox("git-merged-patch");
        let cache = sb.join("cache");
        let origin = sb.join("origin.git");
        let main_repo = sb.join("main-repo");
        let wt_pool = sb.join("wt");
        fs::create_dir_all(&wt_pool).unwrap();

        run_git(&sb, &["init", "--bare", origin.to_str().unwrap()]);
        run_git(&sb, &["init", "-b", "main", main_repo.to_str().unwrap()]);
        run_git(&main_repo, &["config", "user.email", "ci@test.local"]);
        run_git(&main_repo, &["config", "user.name", "CI"]);
        fs::write(main_repo.join("README.md"), "init\n").unwrap();
        run_git(&main_repo, &["add", "."]);
        run_git(&main_repo, &["commit", "-m", "init"]);
        run_git(&main_repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run_git(&main_repo, &["push", "-u", "origin", "main"]);

        // 1. Branch merged cleanly via squash/cherry-pick onto main
        let wt_squash = wt_pool.join("wt-squash-merged");
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "feat/squash-ok", wt_squash.to_str().unwrap(), "origin/main"],
        );
        run_git(&wt_squash, &["config", "user.email", "ci@test.local"]);
        run_git(&wt_squash, &["config", "user.name", "CI"]);
        fs::write(wt_squash.join("feature.txt"), "squash payload\n").unwrap();
        run_git(&wt_squash, &["add", "."]);
        run_git(&wt_squash, &["commit", "-m", "feat: squash payload"]);

        // Simulate squash-merge onto origin/main
        let sha_out = Command::new("git")
            .args(["-C", wt_squash.to_str().unwrap(), "rev-parse", "HEAD"])
            .output()
            .unwrap();
        let feat_sha = String::from_utf8_lossy(&sha_out.stdout).trim().to_string();
        run_git(&main_repo, &["cherry-pick", &feat_sha]);
        run_git(
            &main_repo,
            &["commit", "--amend", "--no-edit", "--date=2025-01-01T00:00:00Z"],
        );
        run_git(&main_repo, &["push", "origin", "main"]);
        run_git(&wt_squash, &["fetch", "origin"]);
        backdate_dir_tree(&wt_squash, 48);

        // 2. Dirty worktree -> GUARDED (dirty=1)
        let wt_dirty = wt_pool.join("wt-dirty");
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "feat/dirty", wt_dirty.to_str().unwrap(), "origin/main"],
        );
        fs::write(wt_dirty.join("untracked.txt"), "wip").unwrap();
        backdate_dir_tree(&wt_dirty, 48);

        // 3. Unpushed & unmerged worktree -> GUARDED (unpushed=1, unmerged)
        let wt_unpushed = wt_pool.join("wt-unpushed");
        run_git(
            &main_repo,
            &["worktree", "add", "-b", "feat/unpushed", wt_unpushed.to_str().unwrap(), "origin/main"],
        );
        run_git(&wt_unpushed, &["config", "user.email", "ci@test.local"]);
        run_git(&wt_unpushed, &["config", "user.name", "CI"]);
        fs::write(wt_unpushed.join("ahead.txt"), "work").unwrap();
        run_git(&wt_unpushed, &["add", "."]);
        run_git(&wt_unpushed, &["commit", "-m", "ahead commit"]);
        backdate_dir_tree(&wt_unpushed, 48);

        let opts = ScanOptions {
            roots: vec![wt_pool.clone()],
            min_age_secs: 24 * 3600,
            cache_dir: cache.clone(),
            check_live_sessions: false,
            extra_live_paths: Vec::new(),
            check_gh_pr_merged: false,
            ..Default::default()
        };
        let plan = scan_with_options(&opts).unwrap();
        let find = |p: &Path| {
            let key = normalize_path_key(p);
            plan.items
                .iter()
                .find(|it| normalize_path_key(Path::new(&it.path)) == key)
                .cloned()
                .unwrap()
        };

        let sq_it = find(&wt_squash);
        assert_eq!(sq_it.bucket, Bucket::Safe, "squash-merged reasons: {:?}", sq_it.reasons);
        assert!(!sq_it.patch_backup.is_empty());
        let patch_body = fs::read_to_string(&sq_it.patch_backup).unwrap();
        assert!(patch_body.contains("squash payload"));

        assert_eq!(find(&wt_dirty).bucket, Bucket::Guarded);
        assert_eq!(find(&wt_unpushed).bucket, Bucket::Guarded);

        let app = apply_with_live_paths(&cache, &plan.token, false, false, &[]).unwrap();
        assert_eq!(app.applied_count, 1);
        assert!(!wt_squash.exists());
        assert!(!app.pruned_repos.is_empty());

        let undo = undo_with_options(&cache, &plan.token).unwrap();
        assert_eq!(undo.restored_count, 1);
        assert!(wt_squash.is_dir());

        let _ = fs::remove_dir_all(&sb);
    }

    #[cfg(windows)]
    #[test]
    fn junction_reparse_point_is_never_followed_or_deleted() {
        let sb = make_temp_sandbox("junction");
        let cache = sb.join("cache");
        let temp = sb.join("temp");
        let target = sb.join("precious-target");
        fs::create_dir_all(&temp).unwrap();
        fs::create_dir_all(&target).unwrap();
        let secret_file = target.join("precious.txt");
        fs::write(&secret_file, "DO NOT DELETE").unwrap();

        let junction = temp.join("kilop-e2e-junction");
        let st = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                target.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(st.status.success());

        let opts = ScanOptions {
            roots: vec![temp.clone()],
            e2e_age_secs: 0,
            temp_age_secs: 0,
            cache_dir: cache.clone(),
            check_live_sessions: false,
            ..Default::default()
        };
        let plan = scan_with_options(&opts).unwrap();
        assert_eq!(plan.summary.safe_count, 0);
        assert_eq!(plan.summary.guarded_count, 1);
        assert!(plan.items[0].reasons.contains(&"reparse-point".to_string()));

        let app = apply_with_live_paths(&cache, &plan.token, true, false, &[]).unwrap();
        assert_eq!(app.applied_count, 0);
        assert!(secret_file.is_file());

        let _ = fs::remove_dir(&junction);
        let _ = fs::remove_dir_all(&sb);
    }

    #[test]
    fn proactive_anti_litter_quarantines_fresh_probes_and_spares_ban_git_old() {
        let sb = make_temp_sandbox("anti-litter");
        let cache = sb.join("cache");
        let root_c = sb.join("c_root");
        let home = sb.join("home");
        let projects = sb.join("projects");
        for d in [&root_c, &home, &projects] {
            fs::create_dir_all(d).unwrap();
        }

        // Newly dropped probes (< 15m) -> quarantined
        let fresh_c = root_c.join("c");
        fs::create_dir_all(&fresh_c).unwrap();
        fs::write(fresh_c.join("x.txt"), "1").unwrap();
        let fresh_tmp_cjs = root_c.join("tmp-probe.cjs");
        fs::write(&fresh_tmp_cjs, "console.log(1)").unwrap();
        let fresh_null = home.join(".null");
        fs::write(&fresh_null, "").unwrap();
        let fresh_patch = home.join("oops.patch");
        fs::write(&fresh_patch, "diff --git").unwrap();

        // Spared items: BAN DLL, primary kilop/kilop-work, git repo, old pre-existing file, LIVE_SESSION
        let dll = root_c.join("appverifUI.dll");
        fs::write(&dll, "MZ").unwrap();
        let kilop = projects.join("kilop");
        fs::create_dir_all(kilop.join(".git")).unwrap();
        let kilop_work = projects.join("kilop-work");
        fs::create_dir_all(&kilop_work).unwrap();
        fs::write(kilop_work.join(".git"), "gitdir: ../kilop/.git/worktrees/w").unwrap();
        let old_patch = home.join("old-preexisting.patch");
        fs::write(&old_patch, "old").unwrap();
        backdate_file(&old_patch, 2);

        let live_proj = projects.join("Admin");
        fs::create_dir_all(&live_proj).unwrap();

        let roots = AntiLitterRoots {
            drive_root: Some(root_c.clone()),
            home: Some(home.clone()),
            projects: Some(projects.clone()),
        };
        let rep = enforce_proactive_anti_litter(&roots, &cache, &[live_proj.clone()], 900);
        assert_eq!(rep.quarantined.len(), 4);
        assert!(!fresh_c.exists());
        assert!(!fresh_tmp_cjs.exists());
        assert!(!fresh_null.exists());
        assert!(!fresh_patch.exists());
        assert!(dll.exists());
        assert!(kilop.exists());
        assert!(kilop_work.exists());
        assert!(old_patch.exists());
        assert!(live_proj.exists());

        // Undo restores the 4 anti-litter quarantined items cleanly
        let undo = undo_with_options(&cache, &rep.token).unwrap();
        assert_eq!(undo.restored_count, 4);
        assert!(fresh_c.is_dir());
        assert!(fresh_patch.is_file());

        let _ = fs::remove_dir_all(&sb);
    }

    #[test]
    fn purge_trash_respects_quarantine_age_not_payload_age() {
        let sb = make_temp_sandbox("purge");
        let cache = sb.join("cache");
        let temp = sb.join("temp");
        fs::create_dir_all(&temp).unwrap();

        let old_dir = temp.join("kilop-e2e-oldpayload");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join("x.txt"), "payload").unwrap();
        backdate_dir_tree(&old_dir, 30 * 24);

        let opts = ScanOptions {
            roots: vec![temp.clone()],
            e2e_age_secs: 3600,
            cache_dir: cache.clone(),
            check_live_sessions: false,
            ..Default::default()
        };
        let plan = scan_with_options(&opts).unwrap();
        let app = apply_with_live_paths(&cache, &plan.token, false, false, &[]).unwrap();
        assert_eq!(app.applied_count, 1);

        let p1 = purge_trash_with_options(&cache, 7 * 86_400).unwrap();
        assert_eq!(p1.purged_count, 0);
        assert_eq!(p1.skipped_count, 1);

        let tdir = app.trash_dir.unwrap();
        backdate_file(&tdir.join("manifest.jsonl"), 10 * 24);
        let p2 = purge_trash_with_options(&cache, 7 * 86_400).unwrap();
        assert_eq!(p2.purged_count, 1);
        assert!(!tdir.exists());

        let _ = fs::remove_dir_all(&sb);
    }
}
