use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use crate::config::{home_dir, resolve_data_dir};
use crate::json::{parse_json, to_json_pretty, JsonValue};
use crate::ledger::Ledger;
use crate::time_util::{parse_rfc3339_utc_secs, unix_secs_now};

#[derive(Debug, Clone)]
pub struct AgySessionEntry {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub run_state: String,
    pub updated_ts: i64,
    pub workspace: String,
    pub source: String,
    pub presence_locked: bool,
    pub is_live: bool,
    pub omp_status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OmpRoomEntry {
    pub name: String,
    pub repo: String,
    pub branch: String,
    pub status: String,
    pub current_task: String,
    pub title: String,
    pub last_active: i64,
    pub turn_open: bool,
    pub harness_stale: bool,
    pub is_live: bool,
}

#[derive(Debug, Clone)]
pub struct LsOptions {
    pub show_all: bool,
    pub filter_dir: PathBuf,
    pub as_json: bool,
    pub gemini_dir: PathBuf,
    pub data_dir: PathBuf,
    pub agy_sessions_dirs: Vec<PathBuf>,
    pub include_live_ls: bool,
    pub include_omp: bool,
}

impl Default for LsOptions {
    fn default() -> Self {
        let home = home_dir();
        let cwd = std::env::current_dir().unwrap_or_else(|_| home.clone());
        Self {
            show_all: false,
            filter_dir: cwd,
            as_json: false,
            gemini_dir: home.join(".gemini"),
            data_dir: resolve_data_dir(None),
            agy_sessions_dirs: default_agy_sessions_dirs(&home),
            include_live_ls: true,
            include_omp: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LsSnapshot {
    pub agy_sessions: Vec<AgySessionEntry>,
    pub omp_rooms: Vec<OmpRoomEntry>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionCounts {
    pub agy_total: usize,
    pub agy_live: usize,
    pub omp_total: usize,
    pub omp_live: usize,
}

impl LsSnapshot {
    pub fn counts(&self) -> SessionCounts {
        SessionCounts {
            agy_total: self.agy_sessions.len(),
            agy_live: self.agy_sessions.iter().filter(|s| s.is_live).count(),
            omp_total: self.omp_rooms.len(),
            omp_live: self.omp_rooms.iter().filter(|r| r.is_live).count(),
        }
    }
}

pub fn default_agy_sessions_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        home.join(".8sync").join("agy-sessions"),
        home.join(".cache").join("8sync").join("agy-sessions"),
        home.join(".local").join("share").join("8sync").join("agy-sessions"),
    ];
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            dirs.push(PathBuf::from(appdata).join("8sync").join("agy-sessions"));
        }
    }
    dirs
}

pub fn normalize_dir_key(p: &Path) -> String {
    let s = p.display().to_string().replace('\\', "/");
    let trimmed = if s.len() > 3 {
        s.trim_end_matches('/')
    } else {
        s.as_str()
    };
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

pub fn expand_tilde(raw: &str, home: &Path) -> String {
    let t = raw.trim();
    if t == "~" {
        return home.display().to_string();
    }
    if let Some(rest) = t.strip_prefix("~/").or_else(|| t.strip_prefix("~\\")) {
        return home.join(rest).display().to_string();
    }
    t.to_string()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn decode_file_uri(uri: &str) -> String {
    let rest = uri
        .strip_prefix("file:///")
        .or_else(|| uri.strip_prefix("file://"))
        .unwrap_or(uri);
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    {
        decoded.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        if uri.starts_with("file:///") && !decoded.starts_with('/') {
            format!("/{}", decoded)
        } else {
            decoded
        }
    }
}

fn load_project_workspaces(gemini_dir: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let projects_dir = gemini_dir.join("config").join("projects");
    let Ok(rd) = fs::read_dir(&projects_dir) else {
        return map;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = parse_json(&raw) else {
            continue;
        };
        let Some(id) = val.get_str("id") else {
            continue;
        };
        if let Some(resources) = val
            .get_path(&["projectResources", "resources"])
            .and_then(|x| x.as_arr())
        {
            for res in resources {
                if let Some(uri) = res
                    .get_path(&["gitFolder", "folderUri"])
                    .or_else(|| res.get_path(&["folder", "folderUri"]))
                    .and_then(|x| x.as_str())
                {
                    let ws = decode_file_uri(uri);
                    if !ws.is_empty() {
                        map.insert(id.to_string(), ws);
                        break;
                    }
                }
            }
        }
    }
    map
}

#[cfg(windows)]
pub fn is_file_locked(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    match fs::OpenOptions::new().read(true).share_mode(0).open(path) {
        Ok(_) => false,
        Err(e) => {
            matches!(e.raw_os_error(), Some(32) | Some(33) | Some(5))
                || e.kind() == std::io::ErrorKind::PermissionDenied
        }
    }
}

#[cfg(not(windows))]
pub fn is_file_locked(_path: &Path) -> bool {
    false
}

fn query_live_ls_conversations() -> Option<JsonValue> {
    let addr = std::env::var("ANTIGRAVITY_LS_ADDRESS").ok()?;
    let csrf = std::env::var("ANTIGRAVITY_CSRF_TOKEN").ok()?;
    let addr = addr.trim();
    let csrf = csrf.trim();
    if addr.is_empty() || csrf.is_empty() {
        return None;
    }

    let url = if addr.starts_with("http://") || addr.starts_with("https://") {
        format!(
            "{}/product.v1.ConversationService/ListConversations",
            addr.trim_end_matches('/')
        )
    } else {
        format!(
            "http://{}/product.v1.ConversationService/ListConversations",
            addr
        )
    };
    let curl_bin = if cfg!(windows) { "curl.exe" } else { "curl" };
    let csrf_hdr = format!("x-antigravity-csrf-token: {}", csrf);

    let out = Command::new(curl_bin)
        .args([
            "-sS",
            "--max-time",
            "3",
            "-X",
            "POST",
            &url,
            "-H",
            "Content-Type: application/json",
            "-H",
            "Connect-Protocol-Version: 1",
            "-H",
            &csrf_hdr,
            "-d",
            r#"{"pageSize":100,"includeArchived":false}"#,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let body = String::from_utf8(out.stdout).ok()?;
    parse_json(&body).ok()
}

pub fn parse_omp_rooms_json(raw: &str, home: &Path, now_secs: i64) -> Vec<OmpRoomEntry> {
    let Ok(val) = parse_json(raw) else {
        return Vec::new();
    };
    let Some(arr) = val.as_arr() else {
        return Vec::new();
    };
    let mut rooms = Vec::new();
    for item in arr {
        let name = item.get_str("name").unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let repo_raw = item.get_str("repo").unwrap_or("");
        let repo = if repo_raw.is_empty() {
            String::new()
        } else {
            expand_tilde(repo_raw, home)
        };
        let status = item.get_str("status").unwrap_or("idle").to_string();
        let last_active = item
            .get("last_active")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        let turn_open = item.get_bool("turn_open").unwrap_or(false);
        let harness_stale = item.get_bool("harness_stale").unwrap_or(false);
        let age_secs = now_secs.saturating_sub(last_active).max(0);
        let status_lower = status.to_lowercase();
        let is_live = matches!(status_lower.as_str(), "running" | "active")
            || (turn_open && age_secs < 86_400)
            || (!harness_stale && age_secs < 1800 && status_lower != "stopped");
        rooms.push(OmpRoomEntry {
            name,
            repo,
            branch: item.get_str("branch").unwrap_or("").to_string(),
            status,
            current_task: item.get_str("current_task").unwrap_or("").to_string(),
            title: item.get_str("title").unwrap_or("").to_string(),
            last_active,
            turn_open,
            harness_stale,
            is_live,
        });
    }
    rooms.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| b.last_active.cmp(&a.last_active))
            .then_with(|| a.name.cmp(&b.name))
    });
    rooms
}

fn query_omp_rooms(home: &Path, now_secs: i64) -> Vec<OmpRoomEntry> {
    let out = match Command::new("8sync")
        .args(["ls", "--all", "--json"])
        .output()
    {
        Ok(o) if o.status.success() => o,
        #[cfg(windows)]
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match Command::new("cmd")
                .args(["/C", "8sync", "ls", "--all", "--json"])
                .output()
            {
                Ok(o) if o.status.success() => o,
                _ => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    let Ok(raw) = String::from_utf8(out.stdout) else {
        return Vec::new();
    };
    parse_omp_rooms_json(&raw, home, now_secs)
}

fn mtime_unix_secs(path: &Path) -> i64 {
    fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn merge_entry(
    map: &mut BTreeMap<String, AgySessionEntry>,
    id: String,
    title: &str,
    summary: &str,
    run_state: &str,
    updated_ts: i64,
    workspace: &str,
    source: &str,
    presence_locked: bool,
) {
    let entry = map.entry(id.clone()).or_insert_with(|| AgySessionEntry {
        id,
        title: String::new(),
        summary: String::new(),
        run_state: String::new(),
        updated_ts: 0,
        workspace: String::new(),
        source: String::new(),
        presence_locked: false,
        is_live: false,
        omp_status: None,
    });
    if !title.is_empty() && entry.title.is_empty() {
        entry.title = title.to_string();
    }
    if !summary.is_empty() && entry.summary.is_empty() {
        entry.summary = summary.to_string();
    }
    if !run_state.is_empty() && (entry.run_state.is_empty() || run_state == "RUN_STATE_RUNNING") {
        entry.run_state = run_state.to_string();
    }
    if updated_ts > entry.updated_ts {
        entry.updated_ts = updated_ts;
    }
    if !workspace.is_empty() && entry.workspace.is_empty() {
        entry.workspace = workspace.to_string();
    }
    if !source.is_empty() {
        if entry.source.is_empty() {
            entry.source = source.to_string();
        } else if !entry.source.split(',').any(|s| s == source) {
            entry.source.push(',');
            entry.source.push_str(source);
        }
    }
    if presence_locked {
        entry.presence_locked = true;
    }
}

fn workspace_matches_filter(workspace: &str, filter_dir: &Path) -> bool {
    if workspace.is_empty() {
        return false;
    }
    let ws_norm = normalize_dir_key(Path::new(workspace));
    let flt_norm = normalize_dir_key(filter_dir);
    ws_norm == flt_norm
        || ws_norm.starts_with(&format!("{}/", flt_norm))
        || flt_norm.starts_with(&format!("{}/", ws_norm))
}

pub fn collect_snapshot(opts: &LsOptions) -> LsSnapshot {
    let home = home_dir();
    let now_secs = unix_secs_now();
    let project_ws = load_project_workspaces(&opts.gemini_dir);
    let mut map: BTreeMap<String, AgySessionEntry> = BTreeMap::new();

    // 1. Live Antigravity Language Server ListConversations
    if opts.include_live_ls {
        if let Some(val) = query_live_ls_conversations() {
            if let Some(convs) = val.get("conversations").and_then(|x| x.as_arr()) {
                for c in convs {
                    let Some(id) = c.get_str("id") else {
                        continue;
                    };
                    let title = c
                        .get_path(&["annotations", "title"])
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let summary = c
                        .get_path(&["state", "summary"])
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let run_state = c
                        .get_path(&["state", "runState"])
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let upd = c
                        .get_path(&["state", "updateTime"])
                        .or_else(|| c.get_path(&["metadata", "createTime"]))
                        .and_then(|x| x.as_str())
                        .and_then(parse_rfc3339_utc_secs)
                        .unwrap_or(0);
                    let pid = c
                        .get_path(&["metadata", "projectId"])
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let ws = project_ws.get(pid).map(|s| s.as_str()).unwrap_or("");
                    merge_entry(
                        &mut map,
                        id.to_string(),
                        title,
                        summary,
                        run_state,
                        upd,
                        ws,
                        "ls",
                        false,
                    );
                }
            }
        }
    }

    // 2. Local history.jsonl (~/.gemini/antigravity-cli/history.jsonl)
    let cli_dir = opts.gemini_dir.join("antigravity-cli");
    let history_path = cli_dir.join("history.jsonl");
    if let Ok(file) = File::open(&history_path) {
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            let Ok(v) = parse_json(trimmed) else {
                continue;
            };
            let Some(id) = v.get_str("conversationId").or_else(|| v.get_str("conversation_id")) else {
                continue;
            };
            let ws = v.get_str("workspace").unwrap_or("");
            let disp = v.get_str("display").unwrap_or("");
            let raw_ts = v.get("timestamp").and_then(|x| x.as_i64()).unwrap_or(0);
            let ts_secs = if raw_ts > 10_000_000_000 {
                raw_ts / 1000
            } else {
                raw_ts
            };
            merge_entry(
                &mut map,
                id.to_string(),
                "",
                disp,
                "",
                ts_secs,
                ws,
                "history",
                false,
            );
        }
    }

    // 3. Local oh-my-agy ledger.json
    let ledger = Ledger::load(&opts.data_dir);
    for s in ledger.sessions.values() {
        if s.conversation_id.is_empty() {
            continue;
        }
        merge_entry(
            &mut map,
            s.conversation_id.clone(),
            &s.title,
            "",
            "",
            s.updated_ts,
            &s.cwd,
            "ledger",
            false,
        );
    }

    // 4. Local presence/*.lock (~/.gemini/antigravity-cli/presence/*.lock)
    let presence_dir = cli_dir.join("presence");
    if let Ok(rd) = fs::read_dir(&presence_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("lock") {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let locked = is_file_locked(&p);
            let mtime = mtime_unix_secs(&p);
            let state = if locked { "RUN_STATE_RUNNING" } else { "" };
            merge_entry(
                &mut map,
                stem.to_string(),
                "",
                "",
                state,
                mtime,
                "",
                "presence",
                locked,
            );
        }
    }

    // 5. Optional 8sync agy-sessions/*/index.json
    for base in &opts.agy_sessions_dirs {
        let Ok(rd) = fs::read_dir(base) else {
            continue;
        };
        for entry in rd.flatten() {
            let idx = entry.path().join("index.json");
            if !idx.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&idx) else {
                continue;
            };
            let Ok(val) = parse_json(&raw) else {
                continue;
            };
            let handle_obj = |obj: &JsonValue, map: &mut BTreeMap<String, AgySessionEntry>| {
                let id = obj
                    .get_str("conversationId")
                    .or_else(|| obj.get_str("conversation_id"))
                    .or_else(|| obj.get_str("id"))
                    .or_else(|| obj.get_str("name"))
                    .unwrap_or("");
                if id.is_empty() {
                    return;
                }
                let ws = obj
                    .get_str("workspace")
                    .or_else(|| obj.get_str("cwd"))
                    .or_else(|| obj.get_str("repo"))
                    .unwrap_or("");
                let title = obj.get_str("title").unwrap_or("");
                let summary = obj.get_str("summary").unwrap_or("");
                let state = obj
                    .get_str("runState")
                    .or_else(|| obj.get_str("status"))
                    .unwrap_or("");
                let ts = obj
                    .get("last_active")
                    .or_else(|| obj.get("updated_ts"))
                    .and_then(|x| x.as_i64())
                    .unwrap_or(0);
                merge_entry(
                    map,
                    id.to_string(),
                    title,
                    summary,
                    state,
                    ts,
                    ws,
                    "8sync-agy",
                    false,
                );
            };
            if let Some(arr) = val.get("sessions").and_then(|x| x.as_arr()) {
                for item in arr {
                    handle_obj(item, &mut map);
                }
            } else {
                handle_obj(&val, &mut map);
            }
        }
    }

    // 6. Optional 8sync ls --all --json (omp rooms)
    let mut omp_rooms = if opts.include_omp {
        query_omp_rooms(&home, now_secs)
    } else {
        Vec::new()
    };

    // Finalize live flags and attach matching omp room status per workspace
    let mut omp_by_ws: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in &omp_rooms {
        if !r.repo.is_empty() {
            let key = normalize_dir_key(Path::new(&r.repo));
            let tag = format!("{}({})", r.name, if r.is_live { "live" } else { &r.status });
            omp_by_ws.entry(key).or_default().push(tag);
        }
    }

    let mut sessions: Vec<AgySessionEntry> = map
        .into_values()
        .map(|mut s| {
            let age = now_secs.saturating_sub(s.updated_ts).max(0);
            s.is_live = s.presence_locked
                || s.run_state == "RUN_STATE_RUNNING"
                || (s.run_state.is_empty() && age <= 900 && s.updated_ts > 0);
            if s.run_state.is_empty() {
                s.run_state = if s.is_live {
                    "RUN_STATE_RUNNING".to_string()
                } else {
                    "LOCAL_HISTORY".to_string()
                };
            }
            if !s.workspace.is_empty() {
                let key = normalize_dir_key(Path::new(&s.workspace));
                if let Some(tags) = omp_by_ws.get(&key) {
                    s.omp_status = Some(tags.join(", "));
                }
            }
            s
        })
        .collect();

    if !opts.show_all {
        sessions.retain(|s| workspace_matches_filter(&s.workspace, &opts.filter_dir));
        omp_rooms.retain(|r| workspace_matches_filter(&r.repo, &opts.filter_dir));
    }

    sessions.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| b.updated_ts.cmp(&a.updated_ts))
            .then_with(|| a.id.cmp(&b.id))
    });

    LsSnapshot {
        agy_sessions: sessions,
        omp_rooms,
    }
}

/// Collects live workspace directories from BOTH open `omp` rooms and active `agy` sessions
/// for the `LIVE_SESSION` safety guard in `oh-my-agy clean`.
pub fn collect_live_session_paths(include_external_tools: bool) -> Vec<PathBuf> {
    let opts = LsOptions {
        show_all: true,
        include_live_ls: include_external_tools,
        include_omp: include_external_tools,
        ..Default::default()
    };
    collect_live_session_paths_with_opts(&opts)
}

pub fn collect_live_session_paths_with_opts(opts: &LsOptions) -> Vec<PathBuf> {
    let snap = collect_snapshot(opts);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in snap.agy_sessions {
        if s.is_live && !s.workspace.is_empty() {
            let p = PathBuf::from(&s.workspace);
            let k = normalize_dir_key(&p);
            if seen.insert(k) {
                out.push(p);
            }
        }
    }
    for r in snap.omp_rooms {
        if r.is_live && !r.repo.is_empty() {
            let p = PathBuf::from(&r.repo);
            let k = normalize_dir_key(&p);
            if seen.insert(k) {
                out.push(p);
            }
        }
    }
    out
}

fn format_rel_age(updated_ts: i64, now_secs: i64) -> String {
    if updated_ts <= 0 {
        return "-".to_string();
    }
    let secs = now_secs.saturating_sub(updated_ts).max(0) as u64;
    if secs < 60 {
        format!("{}s ago", secs)
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

fn trunc_cell(s: &str, max_chars: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ").replace('|', "\\|");
    let count = clean.chars().count();
    if count <= max_chars || max_chars < 2 {
        clean
    } else {
        let prefix: String = clean.chars().take(max_chars - 1).collect();
        format!("{}…", prefix)
    }
}

pub fn render_snapshot(snap: &LsSnapshot, opts: &LsOptions) -> String {
    if opts.as_json {
        let agy_arr: Vec<JsonValue> = snap
            .agy_sessions
            .iter()
            .map(|s| {
                let mut m = BTreeMap::new();
                m.insert("id".into(), JsonValue::String(s.id.clone()));
                m.insert("title".into(), JsonValue::String(s.title.clone()));
                m.insert("summary".into(), JsonValue::String(s.summary.clone()));
                m.insert("runState".into(), JsonValue::String(s.run_state.clone()));
                m.insert("updated_ts".into(), JsonValue::Number(s.updated_ts as f64));
                m.insert("workspace".into(), JsonValue::String(s.workspace.clone()));
                m.insert("source".into(), JsonValue::String(s.source.clone()));
                m.insert("presence_locked".into(), JsonValue::Bool(s.presence_locked));
                m.insert("live".into(), JsonValue::Bool(s.is_live));
                if let Some(omp) = &s.omp_status {
                    m.insert("omp_status".into(), JsonValue::String(omp.clone()));
                }
                JsonValue::Object(m)
            })
            .collect();
        let omp_arr: Vec<JsonValue> = snap
            .omp_rooms
            .iter()
            .map(|r| {
                let mut m = BTreeMap::new();
                m.insert("name".into(), JsonValue::String(r.name.clone()));
                m.insert("repo".into(), JsonValue::String(r.repo.clone()));
                m.insert("branch".into(), JsonValue::String(r.branch.clone()));
                m.insert("status".into(), JsonValue::String(r.status.clone()));
                m.insert("current_task".into(), JsonValue::String(r.current_task.clone()));
                m.insert("title".into(), JsonValue::String(r.title.clone()));
                m.insert("last_active".into(), JsonValue::Number(r.last_active as f64));
                m.insert("turn_open".into(), JsonValue::Bool(r.turn_open));
                m.insert("harness_stale".into(), JsonValue::Bool(r.harness_stale));
                m.insert("live".into(), JsonValue::Bool(r.is_live));
                JsonValue::Object(m)
            })
            .collect();
        let mut root = BTreeMap::new();
        root.insert(
            "scope".into(),
            JsonValue::String(if opts.show_all {
                "all".to_string()
            } else {
                opts.filter_dir.display().to_string()
            }),
        );
        root.insert("agy_sessions".into(), JsonValue::Array(agy_arr));
        root.insert("omp_rooms".into(), JsonValue::Array(omp_arr));
        return to_json_pretty(&JsonValue::Object(root));
    }

    let now_secs = unix_secs_now();
    let counts = snap.counts();
    let scope_txt = if opts.show_all {
        "all workspaces".to_string()
    } else {
        format!("`{}`", opts.filter_dir.display())
    };

    let mut out = String::new();
    out.push_str(&format!(
        "## 🛰️ Active Antigravity (`agy`) & `omp` Sessions ({})\n\n",
        scope_txt
    ));
    out.push_str(&format!(
        "- **agy sessions**: {} total (**{} live**) · **omp rooms**: {} total (**{} live**)\n\n",
        counts.agy_total,
        counts.agy_live,
        counts.omp_total,
        counts.omp_live
    ));

    if snap.agy_sessions.is_empty() {
        out.push_str("_No matching `agy` sessions found._\n");
    } else {
        out.push_str("| ID | Title / Summary | Run State | Updated | Workspace | OMP Room |\n");
        out.push_str("| :--- | :--- | :--- | :--- | :--- | :--- |\n");
        for s in &snap.agy_sessions {
            let short_id: String = s.id.chars().take(8).collect();
            let label = if !s.title.is_empty() {
                s.title.as_str()
            } else if !s.summary.is_empty() {
                s.summary.as_str()
            } else {
                "-"
            };
            let state_badge = if s.is_live {
                format!("🟢 {}", s.run_state)
            } else {
                s.run_state.clone()
            };
            let ws_txt = if s.workspace.is_empty() {
                "-".to_string()
            } else {
                trunc_cell(&s.workspace, 48)
            };
            let omp_txt = s.omp_status.as_deref().unwrap_or("-");
            out.push_str(&format!(
                "| `{}` | {} | `{}` | {} | `{}` | {} |\n",
                short_id,
                trunc_cell(label, 52),
                state_badge,
                format_rel_age(s.updated_ts, now_secs),
                ws_txt,
                trunc_cell(omp_txt, 28)
            ));
        }
    }

    if !snap.omp_rooms.is_empty() {
        out.push_str("\n### 🤖 `omp` Rooms (`8sync ls`)\n\n");
        out.push_str("| Room | Status | Updated | Repo | Task / Title |\n");
        out.push_str("| :--- | :--- | :--- | :--- | :--- |\n");
        for r in &snap.omp_rooms {
            let badge = if r.is_live {
                format!("🟢 {}", r.status)
            } else {
                r.status.clone()
            };
            let task = if !r.current_task.is_empty() {
                r.current_task.as_str()
            } else if !r.title.is_empty() {
                r.title.as_str()
            } else {
                "-"
            };
            out.push_str(&format!(
                "| `{}` | `{}` | {} | `{}` | {} |\n",
                trunc_cell(&r.name, 22),
                badge,
                format_rel_age(r.last_active, now_secs),
                trunc_cell(&r.repo, 46),
                trunc_cell(task, 44)
            ));
        }
    }

    out
}

fn print_ls_help() {
    println!(
        r#"oh-my-agy ls (alias: `oh-my-agy agy ls`, skill `/agy-ls`) — List Live `agy` & `omp` Sessions

USAGE:
  oh-my-agy ls [OPTIONS]
  oh-my-agy agy ls [OPTIONS]

OPTIONS:
  --all           Show sessions across all workspaces (default: filter to --dir / cwd)
  --dir <path>    Filter sessions to workspace directory (alias: --cwd)
  --json          Output structured JSON (default: Markdown table)
  --markdown      Output Markdown table
"#
    );
}

pub fn cmd_ls(args: &[String]) -> i32 {
    let mut opts = LsOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" | "-a" => opts.show_all = true,
            "--dir" | "--cwd" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("error: {} requires a directory path", args[i]);
                    return 2;
                };
                opts.filter_dir = PathBuf::from(v);
                i += 2;
                continue;
            }
            "--json" => opts.as_json = true,
            "--markdown" | "--md" => opts.as_json = false,
            "-h" | "--help" | "help" => {
                print_ls_help();
                return 0;
            }
            other => {
                eprintln!("error: unknown ls flag '{}'", other);
                return 2;
            }
        }
        i += 1;
    }

    let snap = collect_snapshot(&opts);
    let _ = writeln!(io::stdout(), "{}", render_snapshot(&snap, &opts));
    0
}

pub fn cmd_agy(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_ls_help();
        return 0;
    }
    match args[0].as_str() {
        "ls" => cmd_ls(&args[1..]),
        other => {
            eprintln!("error: unknown agy subcommand '{}' (expected `ls`)", other);
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time_util::unix_nanos_now;

    #[test]
    fn collects_presence_history_and_filters_by_dir_and_live_paths() {
        let tmp = std::env::temp_dir().join(format!("oh-my-agy-ls-{}", unix_nanos_now()));
        let gemini = tmp.join(".gemini");
        let cli = gemini.join("antigravity-cli");
        let pres = cli.join("presence");
        let proj = gemini.join("config").join("projects");
        let agy_sess = tmp.join("agy-sessions").join("demo");
        let data_dir = cli.join("oh-my-agy");
        fs::create_dir_all(&pres).unwrap();
        fs::create_dir_all(&proj).unwrap();
        fs::create_dir_all(&agy_sess).unwrap();
        fs::create_dir_all(&data_dir).unwrap();

        let ws_a = tmp.join("ws-alpha");
        let ws_b = tmp.join("ws-beta");
        fs::create_dir_all(&ws_a).unwrap();
        fs::create_dir_all(&ws_b).unwrap();

        let now = unix_secs_now();
        let h1 = format!(
            "{{\"display\":\"Work on alpha\",\"timestamp\":{},\"workspace\":\"{}\",\"conversationId\":\"aaaa1111-0000-0000-0000-000000000001\"}}\n\
             {{\"display\":\"Old beta\",\"timestamp\":{},\"workspace\":\"{}\",\"conversationId\":\"bbbb2222-0000-0000-0000-000000000002\"}}\n",
            now,
            ws_a.display().to_string().replace('\\', "\\\\"),
            now - 86_400,
            ws_b.display().to_string().replace('\\', "\\\\")
        );
        fs::write(cli.join("history.jsonl"), h1).unwrap();

        let lock_a = pres.join("aaaa1111-0000-0000-0000-000000000001.lock");
        fs::write(&lock_a, "").unwrap();
        #[cfg(windows)]
        let _hold = fs::OpenOptions::new().read(true).write(true).open(&lock_a).unwrap();

        fs::write(
            agy_sess.join("index.json"),
            format!(
                "{{\"id\":\"cccc3333-0000-0000-0000-000000000003\",\"workspace\":\"{}\",\"title\":\"Third session\",\"runState\":\"RUN_STATE_IDLE\",\"last_active\":{}}}",
                ws_b.display().to_string().replace('\\', "\\\\"),
                now - 3600
            ),
        )
        .unwrap();

        // Filter to ws_a -> only alpha session returned
        let opts_a = LsOptions {
            show_all: false,
            filter_dir: ws_a.clone(),
            as_json: false,
            gemini_dir: gemini.clone(),
            data_dir: data_dir.clone(),
            agy_sessions_dirs: vec![tmp.join("agy-sessions")],
            include_live_ls: false,
            include_omp: false,
        };
        let snap_a = collect_snapshot(&opts_a);
        assert_eq!(snap_a.agy_sessions.len(), 1);
        assert_eq!(
            snap_a.agy_sessions[0].id,
            "aaaa1111-0000-0000-0000-000000000001"
        );
        assert!(snap_a.agy_sessions[0].is_live);

        // --all -> all 3 sessions returned, live paths contains ws_a
        let opts_all = LsOptions {
            show_all: true,
            as_json: true,
            ..opts_a
        };
        let snap_all = collect_snapshot(&opts_all);
        assert_eq!(snap_all.agy_sessions.len(), 3);
        let json_str = render_snapshot(&snap_all, &opts_all);
        assert!(parse_json(&json_str).is_ok());

        let live_paths = collect_live_session_paths_with_opts(&opts_all);
        assert!(live_paths
            .iter()
            .any(|p| normalize_dir_key(p) == normalize_dir_key(&ws_a)));

        #[cfg(windows)]
        drop(_hold);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_omp_rooms_and_detects_live_vs_stale_uat() {
        let now = unix_secs_now();
        let home = PathBuf::from(r"C:\Users\Admin");
        let raw = format!(
            "[
              {{\"name\":\"core\",\"status\":\"running\",\"last_active\":{},\"turn_open\":false,\"harness_stale\":false,\"repo\":\"C:\\\\Users\\\\Projects\\\\kilop\"}},
              {{\"name\":\"old-uat\",\"status\":\"idle\",\"last_active\":{},\"turn_open\":true,\"harness_stale\":true,\"repo\":\"C:\\\\Users\\\\Projects\\\\test-bot\\\\ask19\"}}
            ]",
            now - 30,
            now - 300_000
        );
        let rooms = parse_omp_rooms_json(&raw, &home, now);
        assert_eq!(rooms.len(), 2);
        assert!(rooms[0].is_live);
        assert!(!rooms[1].is_live);
    }
}
