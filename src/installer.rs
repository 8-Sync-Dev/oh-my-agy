use std::collections::BTreeMap;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::config::{config_path, home_dir, OhMyAgyConfig};
use crate::json::{parse_json, to_json_pretty, JsonValue};
use crate::ledger::{ledger_path, Ledger};
use crate::time_util::unix_nanos_now;

pub fn default_settings_path() -> PathBuf {
    home_dir()
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json")
}

pub const BIN_NAME: &str = if cfg!(windows) {
    "oh-my-agy.exe"
} else {
    "oh-my-agy"
};

pub fn default_bin_dir() -> PathBuf {
    home_dir().join(".local").join("bin")
}

#[cfg(not(windows))]
fn to_tilde_path(path: &Path) -> String {
    let home = home_dir();
    if let Ok(rel) = path.strip_prefix(&home) {
        format!("~/{}", rel.display())
    } else {
        path.display().to_string()
    }
}

fn format_cmd_bin(path: &Path) -> String {
    #[cfg(windows)]
    {
        let s = path.display().to_string();
        if s.contains(' ') {
            format!("\"{}\"", s)
        } else {
            s
        }
    }
    #[cfg(not(windows))]
    {
        to_tilde_path(path)
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {}", parent.display(), e))?;
    }
    let tmp = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        unix_nanos_now()
    ));
    fs::write(&tmp, content).map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
    fs::rename(&tmp, path).map_err(|e| format!("failed to replace {}: {}", path.display(), e))?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct YoloStatus {
    pub enabled: bool,
    pub harness_ready: bool,
    pub agent_mode: String,
    pub tool_permission: String,
    pub allow_non_workspace: bool,
    pub artifact_review: String,
    pub sandbox: bool,
    pub queued_messages: String,
}

fn read_settings_object(settings_path: &Path) -> Result<(BTreeMap<String, JsonValue>, Option<String>), String> {
    if !settings_path.exists() {
        return Ok((BTreeMap::new(), None));
    }
    let raw = fs::read_to_string(settings_path)
        .map_err(|e| format!("failed to read {}: {}", settings_path.display(), e))?;
    let parsed = parse_json(&raw).map_err(|e| {
        format!(
            "refusing to overwrite malformed {}: {}",
            settings_path.display(),
            e
        )
    })?;
    match parsed {
        JsonValue::Object(m) => Ok((m, Some(raw))),
        _ => Err(format!(
            "refusing to overwrite {}: root JSON value is not an object",
            settings_path.display()
        )),
    }
}

fn apply_yolo_fields(root_map: &mut BTreeMap<String, JsonValue>, enable: bool, include_harness: bool) {
    if enable {
        root_map.insert("agentMode".into(), JsonValue::String("auto".into()));
        root_map.insert(
            "toolPermission".into(),
            JsonValue::String("always-proceed".into()),
        );
        root_map.insert("allowNonWorkspaceAccess".into(), JsonValue::Bool(true));
        root_map.insert(
            "artifactReviewPolicy".into(),
            JsonValue::String("always-proceed".into()),
        );
        root_map.insert("enableTerminalSandbox".into(), JsonValue::Bool(false));
        if include_harness {
            root_map.insert(
                "queuedMessages".into(),
                JsonValue::String("send-immediately".into()),
            );
        }
    } else {
        root_map.insert(
            "toolPermission".into(),
            JsonValue::String("request-review".into()),
        );
        root_map.insert("allowNonWorkspaceAccess".into(), JsonValue::Bool(false));
        root_map.insert(
            "artifactReviewPolicy".into(),
            JsonValue::String("asks-for-review".into()),
        );
        if include_harness {
            root_map.insert("queuedMessages".into(), JsonValue::String("queue".into()));
        }
    }
}

pub fn inspect_yolo(settings_path: &Path) -> Result<YoloStatus, String> {
    let (map, _) = read_settings_object(settings_path)?;
    let v = JsonValue::Object(map);
    let agent_mode = v.get_str("agentMode").unwrap_or("default").to_string();
    let tool_permission = v
        .get_str("toolPermission")
        .unwrap_or("request-review")
        .to_string();
    let allow_non_workspace = v.get_bool("allowNonWorkspaceAccess").unwrap_or(false);
    let artifact_review = v
        .get_str("artifactReviewPolicy")
        .unwrap_or("asks-for-review")
        .to_string();
    let sandbox = v.get_bool("enableTerminalSandbox").unwrap_or(false);
    let queued_messages = v.get_str("queuedMessages").unwrap_or("queue").to_string();
    let enabled = tool_permission == "always-proceed"
        && allow_non_workspace
        && artifact_review == "always-proceed"
        && !sandbox;
    let harness_ready = enabled && queued_messages == "send-immediately";
    Ok(YoloStatus {
        enabled,
        harness_ready,
        agent_mode,
        tool_permission,
        allow_non_workspace,
        artifact_review,
        sandbox,
        queued_messages,
    })
}

pub fn set_yolo(settings_path: &Path, enable: bool) -> Result<String, String> {
    set_harness_mode(settings_path, enable, false)
}

pub fn set_harness(settings_path: &Path, enable: bool) -> Result<String, String> {
    set_harness_mode(settings_path, enable, true)
}

fn set_harness_mode(settings_path: &Path, enable: bool, include_harness: bool) -> Result<String, String> {
    let (mut root_map, orig_raw) = read_settings_object(settings_path)?;
    if let Some(raw) = orig_raw {
        let bak = settings_path.with_extension("json.oh-my-agy.bak");
        fs::write(&bak, &raw)
            .map_err(|e| format!("failed to write backup {}: {}", bak.display(), e))?;
    }
    apply_yolo_fields(&mut root_map, enable, include_harness);
    let formatted = format!("{}\n", to_json_pretty(&JsonValue::Object(root_map)));
    write_atomic(settings_path, &formatted)?;
    if enable {
        if include_harness {
            Ok(format!(
                "🚀 Full Autonomous Long-Horizon Harness ENABLED in {} (agentMode=auto, toolPermission=always-proceed, allowNonWorkspaceAccess=true, artifactReviewPolicy=always-proceed, enableTerminalSandbox=false, queuedMessages=send-immediately)",
                settings_path.display()
            ))
        } else {
            Ok(format!(
                "⚡ Full YOLO mode ENABLED in {} (agentMode=auto, toolPermission=always-proceed, allowNonWorkspaceAccess=true, artifactReviewPolicy=always-proceed, enableTerminalSandbox=false)",
                settings_path.display()
            ))
        }
    } else {
        Ok(format!(
            "🛡️  Full YOLO / Harness mode DISABLED in {} (restored request-review, allowNonWorkspaceAccess=false, asks-for-review)",
            settings_path.display()
        ))
    }
}

pub fn install(
    data_dir: &Path,
    settings_path: &Path,
    bin_dir: &Path,
    enable_yolo: bool,
) -> Result<String, String> {
    // 1. Copy current executable into bin_dir/oh-my-agy(.exe)
    fs::create_dir_all(bin_dir)
        .map_err(|e| format!("failed to create {}: {}", bin_dir.display(), e))?;
    let dest_bin = bin_dir.join(BIN_NAME);
    let current_exe =
        std::env::current_exe().map_err(|e| format!("failed to locate current exe: {}", e))?;

    let same_file = fs::canonicalize(&current_exe)
        .ok()
        .zip(fs::canonicalize(&dest_bin).ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false);
    if !same_file {
        let tmp_bin = bin_dir.join(format!(
            "oh-my-agy.tmp.{}.{}",
            std::process::id(),
            unix_nanos_now()
        ));
        fs::copy(&current_exe, &tmp_bin)
            .map_err(|e| format!("failed to copy binary to {}: {}", tmp_bin.display(), e))?;
        #[cfg(unix)]
        {
            let mut perms = fs::metadata(&tmp_bin)
                .map_err(|e| format!("failed to stat {}: {}", tmp_bin.display(), e))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&tmp_bin, perms)
                .map_err(|e| format!("failed to chmod {}: {}", tmp_bin.display(), e))?;
        }
        #[cfg(windows)]
        {
            if dest_bin.exists() {
                let old_bin = bin_dir.join(format!(
                    ".oh-my-agy.old.{}.{}.exe",
                    std::process::id(),
                    unix_nanos_now()
                ));
                let _ = fs::rename(&dest_bin, &old_bin);
            }
            if let Ok(entries) = fs::read_dir(bin_dir) {
                for e in entries.flatten() {
                    if e.file_name().to_string_lossy().starts_with(".oh-my-agy.old.") {
                        let _ = fs::remove_file(e.path());
                    }
                }
            }
        }
        fs::rename(&tmp_bin, &dest_bin)
            .map_err(|e| format!("failed to install binary at {}: {}", dest_bin.display(), e))?;
    }

    // 2. Ensure config.json exists
    let cfg = OhMyAgyConfig::load(data_dir);
    if !config_path(data_dir).exists() {
        cfg.save(data_dir)?;
    }

    // 3. Safely parse, back up, and patch settings.json
    let mut root_map = if settings_path.exists() {
        let raw = fs::read_to_string(settings_path)
            .map_err(|e| format!("failed to read {}: {}", settings_path.display(), e))?;
        let parsed = parse_json(&raw).map_err(|e| {
            format!(
                "refusing to overwrite malformed {}: {}",
                settings_path.display(),
                e
            )
        })?;
        match parsed {
            JsonValue::Object(m) => {
                let bak = settings_path.with_extension("json.oh-my-agy.bak");
                fs::write(&bak, &raw)
                    .map_err(|e| format!("failed to write backup {}: {}", bak.display(), e))?;
                m
            }
            _ => {
                return Err(format!(
                    "refusing to overwrite {}: root JSON value is not an object",
                    settings_path.display()
                ));
            }
        }
    } else {
        BTreeMap::new()
    };

    let cmd_bin = format_cmd_bin(&dest_bin);

    let mut status_line = BTreeMap::new();
    status_line.insert("type".into(), JsonValue::String("command".into()));
    status_line.insert(
        "command".into(),
        JsonValue::String(format!("{} statusline", cmd_bin)),
    );
    status_line.insert("enabled".into(), JsonValue::Bool(true));
    status_line.insert("padding".into(), JsonValue::Number(0.0));
    status_line.insert(
        "stack_with_default".into(),
        JsonValue::Bool(cfg.display.stack_with_default),
    );
    root_map.insert("statusLine".into(), JsonValue::Object(status_line));

    let mut title_obj = BTreeMap::new();
    title_obj.insert("type".into(), JsonValue::String("command".into()));
    title_obj.insert(
        "command".into(),
        JsonValue::String(format!("{} title", cmd_bin)),
    );
    title_obj.insert("enabled".into(), JsonValue::Bool(cfg.display.enable_title));
    root_map.insert("title".into(), JsonValue::Object(title_obj));

    if enable_yolo {
        apply_yolo_fields(&mut root_map, true, true);
    }

    let formatted = format!("{}\n", to_json_pretty(&JsonValue::Object(root_map)));
    write_atomic(settings_path, &formatted)?;

    let yolo_note = if enable_yolo {
        "\n🚀 Full Harness & YOLO: ENABLED (always-proceed + non-workspace + auto + send-immediately)"
    } else {
        ""
    };
    Ok(format!(
        "✓ Installed binary: {}\n✓ Updated settings: {} (stack_with_default: {}, title: {})\n✓ Data directory:   {}{}",
        dest_bin.display(),
        settings_path.display(),
        cfg.display.stack_with_default,
        cfg.display.enable_title,
        data_dir.display(),
        yolo_note
    ))
}

pub fn sync_settings_stack_flag(settings_path: &Path, stack: bool) -> Result<(), String> {
    if !settings_path.exists() {
        return Ok(());
    }
    let raw = fs::read_to_string(settings_path)
        .map_err(|e| format!("failed to read {}: {}", settings_path.display(), e))?;
    let mut val = parse_json(&raw)
        .map_err(|e| format!("failed to parse {}: {}", settings_path.display(), e))?;
    if let Some(root) = val.as_obj_mut() {
        if let Some(sl) = root.get_mut("statusLine").and_then(|x| x.as_obj_mut()) {
            sl.insert("stack_with_default".into(), JsonValue::Bool(stack));
            let formatted = format!("{}\n", to_json_pretty(&val));
            write_atomic(settings_path, &formatted)?;
        }
    }
    Ok(())
}

pub fn uninstall(settings_path: &Path) -> Result<String, String> {
    if !settings_path.exists() {
        return Ok(format!(
            "Nothing to uninstall ({} does not exist).",
            settings_path.display()
        ));
    }
    let raw = fs::read_to_string(settings_path)
        .map_err(|e| format!("failed to read {}: {}", settings_path.display(), e))?;
    let mut val = parse_json(&raw).map_err(|e| {
        format!(
            "refusing to modify malformed {}: {}",
            settings_path.display(),
            e
        )
    })?;

    let mut removed = Vec::new();
    if let Some(root) = val.as_obj_mut() {
        for key in ["statusLine", "title"] {
            let is_ours = root
                .get(key)
                .and_then(|v| v.get_str("command"))
                .map(|c| c.contains("oh-my-agy"))
                .unwrap_or(false);
            if is_ours {
                root.remove(key);
                removed.push(key);
            }
        }
    }

    if removed.is_empty() {
        return Ok(format!(
            "No oh-my-agy entries found in {}.",
            settings_path.display()
        ));
    }

    let bak = settings_path.with_extension("json.oh-my-agy.bak");
    fs::write(&bak, &raw)
        .map_err(|e| format!("failed to write backup {}: {}", bak.display(), e))?;
    let formatted = format!("{}\n", to_json_pretty(&val));
    write_atomic(settings_path, &formatted)?;

    Ok(format!(
        "✓ Removed {:?} from {} (backup saved at {})",
        removed,
        settings_path.display(),
        bak.display()
    ))
}

pub fn doctor(data_dir: &Path, settings_path: &Path, bin_dir: &Path) -> String {
    let mut lines = Vec::new();
    lines.push("oh-my-agy doctor:".to_string());

    let bin = bin_dir.join(BIN_NAME);
    if bin.exists() {
        lines.push(format!("  ✓ Binary installed: {}", bin.display()));
    } else {
        lines.push(format!(
            "  ✗ Binary not found at {} (run `oh-my-agy install`)",
            bin.display()
        ));
    }

    let cfg_file = config_path(data_dir);
    let cfg = OhMyAgyConfig::load(data_dir);
    if cfg_file.exists() {
        lines.push(format!(
            "  ✓ Config: {} (theme: {}, stack_with_default: {})",
            cfg_file.display(),
            cfg.theme.as_str(),
            cfg.display.stack_with_default
        ));
    } else {
        lines.push(format!(
            "  • Config using defaults (not yet saved at {})",
            cfg_file.display()
        ));
    }

    let led_file = ledger_path(data_dir);
    let ledger = Ledger::load(data_dir);
    if led_file.exists() {
        lines.push(format!(
            "  ✓ Ledger: {} ({} sessions, {} days recorded)",
            led_file.display(),
            ledger.sessions.len(),
            ledger.daily.len()
        ));
    } else {
        lines.push(format!(
            "  • Ledger not yet initialized (will be created at {})",
            led_file.display()
        ));
    }

    if settings_path.exists() {
        match fs::read_to_string(settings_path).and_then(|s| {
            parse_json(&s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok(v) => {
                let sl_ok = v
                    .get_path(&["statusLine", "command"])
                    .and_then(|x| x.as_str())
                    .map(|c| c.contains("oh-my-agy"))
                    .unwrap_or(false);
                let title_ok = v
                    .get_path(&["title", "command"])
                    .and_then(|x| x.as_str())
                    .map(|c| c.contains("oh-my-agy"))
                    .unwrap_or(false);
                let stack = v
                    .get_path(&["statusLine", "stack_with_default"])
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                lines.push(format!(
                    "  {} settings.json statusLine configured (stack_with_default: {})",
                    if sl_ok { "✓" } else { "✗" },
                    stack
                ));
                lines.push(format!(
                    "  {} settings.json title configured",
                    if title_ok { "✓" } else { "✗" }
                ));
                if let Ok(ys) = inspect_yolo(settings_path) {
                    if ys.harness_ready {
                        lines.push(format!(
                            "  ✓ Full Autonomous Harness: ON (agentMode={}, toolPermission={}, allowNonWorkspaceAccess={}, artifactReviewPolicy={}, queuedMessages={})",
                            ys.agent_mode, ys.tool_permission, ys.allow_non_workspace, ys.artifact_review, ys.queued_messages
                        ));
                    } else if ys.enabled {
                        lines.push(format!(
                            "  ✓ Full YOLO Mode: ON (queuedMessages={} — run `oh-my-agy harness on` for send-immediately steering)",
                            ys.queued_messages
                        ));
                    } else {
                        lines.push(format!(
                            "  • Full Harness / YOLO: OFF (toolPermission={}, allowNonWorkspaceAccess={} — run `oh-my-agy harness on`)",
                            ys.tool_permission, ys.allow_non_workspace
                        ));
                    }
                }
            }
            Err(e) => {
                lines.push(format!(
                    "  ✗ settings.json unreadable or invalid JSON ({}): {}",
                    settings_path.display(),
                    e
                ));
            }
        }
    } else {
        lines.push(format!(
            "  ✗ settings.json not found at {}",
            settings_path.display()
        ));
    }

    lines.push(crate::bridge::inspect_bridge(&home_dir()));

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_preserves_existing_settings_and_uninstall_cleans_up() {
        let root = std::env::temp_dir().join(format!("oh-my-agy-inst-{}", unix_nanos_now()));
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let settings = root.join("settings.json");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            &settings,
            r#"{"useG1Credits": false, "historySize": 2000}"#,
        )
        .unwrap();

        let msg = install(&data_dir, &settings, &bin_dir, false).unwrap();
        assert!(msg.contains("stack_with_default: true"));

        let patched = parse_json(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(patched.get_bool("useG1Credits"), Some(false));
        assert_eq!(patched.get_u64("historySize"), Some(2000));
        assert_eq!(
            patched
                .get_path(&["statusLine", "stack_with_default"])
                .and_then(|x| x.as_bool()),
            Some(true)
        );
        let title_cmd = patched
            .get_path(&["title", "command"])
            .and_then(|x| x.as_str())
            .unwrap();
        assert!(
            title_cmd.contains("oh-my-agy") && title_cmd.ends_with(" title"),
            "unexpected title command: {}",
            title_cmd
        );

        // Toggle Full YOLO on & off
        set_yolo(&settings, true).unwrap();
        assert!(inspect_yolo(&settings).unwrap().enabled);
        set_yolo(&settings, false).unwrap();
        assert!(!inspect_yolo(&settings).unwrap().enabled);

        let umsg = uninstall(&settings).unwrap();
        assert!(umsg.contains("statusLine"));
        let after = parse_json(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(after.get_bool("useG1Credits"), Some(false));
        assert!(after.get("statusLine").is_none());
        assert!(after.get("title").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_refuses_corrupt_settings_json() {
        let root = std::env::temp_dir().join(format!("oh-my-agy-corrupt-{}", unix_nanos_now()));
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let settings = root.join("settings.json");
        fs::create_dir_all(&root).unwrap();
        fs::write(&settings, "{ invalid json").unwrap();

        let res = install(&data_dir, &settings, &bin_dir, false);
        assert!(res.is_err());
        // Original corrupt file left byte-identical
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{ invalid json");

        let _ = fs::remove_dir_all(&root);
    }
}
