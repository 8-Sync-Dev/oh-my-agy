use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::json::{parse_json, to_json_pretty, JsonValue};
use crate::time_util::{unix_nanos_now, unix_secs_now};

const MISSION_REL_DIR: &str = ".agents";
const MISSION_FILENAME: &str = "oh-my-agy-mission.json";
const MAX_CHECKPOINTS: usize = 20;

#[derive(Debug, Clone)]
pub struct Mission {
    pub goal: String,
    pub verify_cmd: Option<String>,
    pub status: String, // "active" | "completed" | "paused"
    pub max_loops: u64,
    pub loops_used: u64,
    pub checkpoints: Vec<String>,
    pub summary: String,
    pub created_ts: i64,
    pub updated_ts: i64,
}

impl Default for Mission {
    fn default() -> Self {
        let now = unix_secs_now();
        Self {
            goal: String::new(),
            verify_cmd: None,
            status: "active".to_string(),
            max_loops: 25,
            loops_used: 0,
            checkpoints: Vec::new(),
            summary: String::new(),
            created_ts: now,
            updated_ts: now,
        }
    }
}

impl Mission {
    pub fn is_active(&self) -> bool {
        self.status == "active" && !self.goal.is_empty()
    }

    pub fn to_json(&self) -> JsonValue {
        let mut m = BTreeMap::new();
        m.insert("goal".into(), JsonValue::String(self.goal.clone()));
        if let Some(cmd) = &self.verify_cmd {
            m.insert("verify_cmd".into(), JsonValue::String(cmd.clone()));
        } else {
            m.insert("verify_cmd".into(), JsonValue::Null);
        }
        m.insert("status".into(), JsonValue::String(self.status.clone()));
        m.insert("max_loops".into(), JsonValue::Number(self.max_loops as f64));
        m.insert(
            "loops_used".into(),
            JsonValue::Number(self.loops_used as f64),
        );
        m.insert(
            "checkpoints".into(),
            JsonValue::Array(
                self.checkpoints
                    .iter()
                    .map(|c| JsonValue::String(c.clone()))
                    .collect(),
            ),
        );
        m.insert("summary".into(), JsonValue::String(self.summary.clone()));
        m.insert(
            "created_ts".into(),
            JsonValue::Number(self.created_ts as f64),
        );
        m.insert(
            "updated_ts".into(),
            JsonValue::Number(self.updated_ts as f64),
        );
        JsonValue::Object(m)
    }

    pub fn from_json(v: &JsonValue) -> Self {
        let checkpoints = v
            .get("checkpoints")
            .and_then(|a| a.as_arr())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            goal: v.get_str("goal").unwrap_or("").to_string(),
            verify_cmd: v
                .get_str("verify_cmd")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            status: v.get_str("status").unwrap_or("paused").to_string(),
            max_loops: v.get_u64("max_loops").unwrap_or(25).max(1),
            loops_used: v.get_u64("loops_used").unwrap_or(0),
            checkpoints,
            summary: v.get_str("summary").unwrap_or("").to_string(),
            created_ts: v.get("created_ts").and_then(|x| x.as_i64()).unwrap_or(0),
            updated_ts: v.get("updated_ts").and_then(|x| x.as_i64()).unwrap_or(0),
        }
    }

    /// Walks up from `cwd` looking for an existing `.agents/oh-my-agy-mission.json`.
    pub fn find_for_cwd(cwd: &Path) -> Option<(PathBuf, Mission)> {
        let mut dir: Option<&Path> = Some(cwd);
        while let Some(cur) = dir {
            let candidate = cur.join(MISSION_REL_DIR).join(MISSION_FILENAME);
            if candidate.is_file() {
                if let Ok(raw) = fs::read_to_string(&candidate) {
                    if let Ok(val) = parse_json(&raw) {
                        return Some((candidate, Mission::from_json(&val)));
                    }
                }
            }
            if cur.join(".git").exists() {
                break;
            }
            dir = cur.parent();
        }
        None
    }

    /// Determines where a new mission file should be created for `cwd`
    /// (repo root if inside a git repository, otherwise `cwd`).
    pub fn file_path_for_start(cwd: &Path) -> PathBuf {
        let mut dir: Option<&Path> = Some(cwd);
        while let Some(cur) = dir {
            if cur.join(".git").exists() {
                return cur.join(MISSION_REL_DIR).join(MISSION_FILENAME);
            }
            dir = cur.parent();
        }
        cwd.join(MISSION_REL_DIR).join(MISSION_FILENAME)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
        }
        let tmp = path.with_extension(format!(
            "tmp.{}.{}",
            std::process::id(),
            unix_nanos_now()
        ));
        let content = format!("{}\n", to_json_pretty(&self.to_json()));
        fs::write(&tmp, content)
            .map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
        fs::rename(&tmp, path)
            .map_err(|e| format!("failed to replace {}: {}", path.display(), e))?;
        Ok(())
    }

    pub fn add_checkpoint(&mut self, note: &str) {
        let trimmed = note.trim();
        if trimmed.is_empty() {
            return;
        }
        self.checkpoints.push(trimmed.to_string());
        if self.checkpoints.len() > MAX_CHECKPOINTS {
            let drain_n = self.checkpoints.len() - MAX_CHECKPOINTS;
            self.checkpoints.drain(0..drain_n);
        }
        self.updated_ts = unix_secs_now();
    }

    pub fn render_anchor(&self) -> String {
        let mut out = format!(
            "[oh-my-agy Active Long-Horizon Mission | Loop {}/{}]\nGoal: {}",
            self.loops_used, self.max_loops, self.goal
        );
        if let Some(cmd) = &self.verify_cmd {
            out.push_str(&format!("\nVerification Gate: `{}`", cmd));
        }
        if !self.checkpoints.is_empty() {
            out.push_str("\nCompleted Checkpoints:");
            for cp in self.checkpoints.iter().rev().take(6).rev() {
                out.push_str(&format!("\n- {}", cp));
            }
        }
        out.push_str("\nProtocol: Keep executing autonomously without asking confirmation. Log milestones via `oh-my-agy mission checkpoint \"...\"` and call `oh-my-agy mission done \"...\"` ONLY once all requirements and the verification gate pass.");
        out
    }
}

pub fn run_verify_command(cwd: &Path, cmd: &str) -> Result<String, String> {
    #[cfg(windows)]
    let output = Command::new("cmd")
        .args(["/C", cmd])
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("failed to run verify command '{}': {}", cmd, e))?;

    #[cfg(not(windows))]
    let output = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("failed to run verify command '{}': {}", cmd, e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut combined = String::new();
    if !stdout.trim().is_empty() {
        combined.push_str(stdout.trim());
    }
    if !stderr.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(stderr.trim());
    }
    // Keep tail concise for terminal/hook feedback
    if combined.len() > 2000 {
        let tail = &combined[combined.len() - 2000..];
        combined = format!("...[truncated]...\n{}", tail);
    }

    if output.status.success() {
        Ok(combined)
    } else {
        let code = output
            .status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal".to_string());
        Err(format!(
            "Verification command `{}` failed (exit {}):\n{}",
            cmd, code, combined
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mission_lifecycle_and_verification_gate() {
        let root = std::env::temp_dir().join(format!("oh-my-agy-mission-{}", unix_nanos_now()));
        fs::create_dir_all(&root).unwrap();

        let fail_cmd = if cfg!(windows) { "exit /b 1" } else { "false" };
        let ok_cmd = if cfg!(windows) { "exit /b 0" } else { "true" };

        let path = Mission::file_path_for_start(&root);
        let mut m = Mission {
            goal: "Ship feature X".into(),
            verify_cmd: Some(fail_cmd.into()),
            max_loops: 10,
            ..Default::default()
        };
        m.add_checkpoint("Phase 1 scaffolded");
        m.save_to(&path).unwrap();

        let (found_path, loaded) = Mission::find_for_cwd(&root).expect("should find mission");
        assert_eq!(found_path, path);
        assert!(loaded.is_active());
        assert_eq!(loaded.checkpoints.len(), 1);

        // Failing verify command blocks completion
        assert!(run_verify_command(&root, loaded.verify_cmd.as_deref().unwrap()).is_err());

        // Passing verify command succeeds
        assert!(run_verify_command(&root, ok_cmd).is_ok());

        let _ = fs::remove_dir_all(&root);
    }
}
