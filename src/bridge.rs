use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::time_util::unix_nanos_now;

const NATIVE_OH_MY_AGY_AGENTS: &[&str] = &[
    "architect-planner",
    "autopilot",
    "bug-hunter",
    "parallel-implementer",
    "verifier-qa",
];

const READONLY_TIER_AGENTS: &[&str] = &[
    "critic",
    "librarian",
    "planner",
    "planner-deep",
    "reviewer",
    "scout",
    "security-reviewer",
];

const WRITE_TIER_AGENTS: &[&str] = &[
    "coder",
    "coder-fast",
    "coder-strong",
    "designer",
    "sonic",
];

const BRIDGE_PLUGIN_NAME: &str = "oh-my-agy-harness";

#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub omp_skills_count: usize,
    pub ecc_skills_count: usize,
    pub commands_bridged: usize,
    pub stale_pruned: usize,
    pub agents_bridged: usize,
    pub plugin_files_synced: usize,
    pub bridge_plugin_dir: PathBuf,
    pub lean: bool,
}

impl SyncReport {
    pub fn format_summary(&self) -> String {
        let mode = if self.lean { "lean" } else { "full" };
        let mut lines = vec![
            format!("✓ Synced 8sync/OMP harness into Antigravity CLI ({} mode):", mode),
            format!("  • 8sync skills (~/.omp/skills)        : {}", self.omp_skills_count),
            format!("  • ECC managed skills                  : {}", self.ecc_skills_count),
            format!("  • Slash commands bridged (/cmd)       : {}", self.commands_bridged),
            format!("  • Tier subagents bridged              : {}", self.agents_bridged),
            format!(
                "  • Bridge plugin directory             : {} (pruned {})",
                self.bridge_plugin_dir.display(),
                self.stale_pruned
            ),
        ];
        if self.plugin_files_synced > 0 {
            lines.push(format!(
                "  • oh-my-agy plugin files refreshed    : {}",
                self.plugin_files_synced
            ));
        }
        lines.join("\n")
    }
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool, String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
    }
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), unix_nanos_now()));
    fs::write(&tmp, content).map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
    fs::rename(&tmp, path).map_err(|e| format!("failed to rename to {}: {}", path.display(), e))?;
    Ok(true)
}

fn copy_dir_recursive_if_changed(src: &Path, dst: &Path) -> Result<usize, String> {
    if !src.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(dst).map_err(|e| format!("failed to create {}: {}", dst.display(), e))?;
    let mut changed = 0usize;
    let entries = fs::read_dir(src).map_err(|e| format!("failed to read {}: {}", src.display(), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let target = dst.join(&name);
        if path.is_dir() {
            changed += copy_dir_recursive_if_changed(&path, &target)?;
        } else if path.is_file() {
            let bytes = fs::read(&path)
                .map_err(|e| format!("failed to read {}: {}", path.display(), e))?;
            let same = fs::read(&target).map(|b| b == bytes).unwrap_or(false);
            if !same {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to create {}: {}", parent.display(), e))?;
                }
                fs::write(&target, &bytes)
                    .map_err(|e| format!("failed to write {}: {}", target.display(), e))?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// Sync bundled `plugins/oh-my-agy` from a local repo checkout (cwd or near current exe) if present.
pub fn sync_local_plugin(home: &Path) -> Result<usize, String> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("plugins").join("oh-my-agy"));
        candidates.push(cwd.join("reference").join("oh-my-agy").join("plugins").join("oh-my-agy"));
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(4) {
            candidates.push(anc.join("plugins").join("oh-my-agy"));
        }
    }
    for src in candidates {
        if src.join("plugin.json").is_file() {
            let dst = home
                .join(".gemini")
                .join("config")
                .join("plugins")
                .join("oh-my-agy");
            return copy_dir_recursive_if_changed(&src, &dst);
        }
    }
    Ok(0)
}

fn split_frontmatter(raw: &str) -> Option<(&str, &str)> {
    let s = raw.trim_start_matches('\u{feff}');
    let rest = s.strip_prefix("---\r\n").or_else(|| s.strip_prefix("---\n"))?;
    if let Some(idx) = rest.find("\n---") {
        let fm = &rest[..idx];
        let after = &rest[idx + 4..];
        let body = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .unwrap_or(after);
        Some((fm, body))
    } else {
        None
    }
}

fn parse_fm_field(fm: &str, key: &str) -> Option<String> {
    let prefix = format!("{}:", key);
    let lines: Vec<&str> = fm.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(&prefix) {
            let val = rest.trim();
            if val == ">-" || val == ">" || val == "|-" || val == "|" {
                let mut parts = Vec::new();
                for next in &lines[idx + 1..] {
                    if next.starts_with(' ') || next.starts_with('\t') {
                        parts.push(next.trim());
                    } else if next.trim().is_empty() {
                        continue;
                    } else {
                        break;
                    }
                }
                let joined = parts.join(" ").trim().to_string();
                return if joined.is_empty() { None } else { Some(joined) };
            }
            let unquoted = val
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(val)
                .trim();
            if !unquoted.is_empty() {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

fn yaml_double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_valid_command_file(file_name: &str) -> bool {
    if file_name.starts_with('.') {
        return false;
    }
    if !file_name.ends_with(".md") {
        return false;
    }
    let stem = &file_name[..file_name.len() - 3];
    if stem.is_empty()
        || stem.contains(".bak")
        || stem.ends_with(".new")
        || stem.ends_with(".tmp")
    {
        return false;
    }
    true
}

fn build_normalized_skill_md(slug: &str, raw: &str, src_dir: &Path) -> Option<String> {
    let (desc, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (parse_fm_field(fm, "description")?, b),
        None => return None,
    };
    let clean_src = src_dir.display().to_string().replace('\\', "/");
    Some(format!(
        "---\nname: {}\ndescription: {}\n---\n\n> **8sync Harness Skill (`{}`)**: Source directory `{}` (scripts/references live there).\n\n{}\n",
        slug,
        yaml_double_quoted(&desc),
        slug,
        clean_src,
        body.trim_start_matches(['\r', '\n'])
    ))
}

fn build_command_skill_md(slug: &str, raw: &str) -> String {
    let (desc, hint, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (
            parse_fm_field(fm, "description"),
            parse_fm_field(fm, "argument-hint"),
            b,
        ),
        None => (None, None, raw),
    };
    let mut full_desc = desc.unwrap_or_else(|| format!("Run the /{} 8sync harness command workflow.", slug));
    if let Some(h) = hint {
        if !full_desc.contains(&h) {
            full_desc = format!("{} (args: {})", full_desc, h);
        }
    }
    format!(
        "---\nname: {}\ndescription: {}\n---\n\n> **Antigravity CLI (`/{}`)**: Treat any user text after `/{}` as `$ARGUMENTS`. Resolve `skill://<name>` at `~/.omp/skills/<name>/SKILL.md` or `~/.omp/agent/managed-skills/<name>/SKILL.md`, and `<ECC>` at `~/.cache/8sync/ecc/`.\n\n{}\n",
        slug,
        yaml_double_quoted(&full_desc),
        slug,
        slug,
        body.trim_start_matches(['\r', '\n'])
    )
}

fn build_tier_agent_md(name: &str, raw: &str, write_access: bool) -> String {
    let (desc, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (parse_fm_field(fm, "description"), b),
        None => (None, raw),
    };
    let description = desc.unwrap_or_else(|| format!("8sync {} tier subagent.", name));
    let tools = if write_access {
        "  - read_file\n  - edit_file\n  - write_file\n  - run_command\n  - search_web"
    } else {
        "  - read_file\n  - run_command\n  - search_web"
    };
    format!(
        "---\nname: {}\ndescription: {}\nmainAgent: false\nsubagent: true\ntools:\n{}\n---\n\n{}\n",
        name,
        yaml_double_quoted(&description),
        tools,
        body.trim_start_matches(['\r', '\n'])
    )
}

fn collect_existing_skill_names(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        if entry.path().join("SKILL.md").is_file() {
            out.insert(entry.file_name().to_string_lossy().to_string());
        }
    }
    out
}

/// Bridge all 8sync/OMP skills, ECC managed skills, slash commands, and tier subagents into
/// Antigravity CLI as a native plugin (`~/.gemini/config/plugins/oh-my-agy-harness/`).
/// Idempotent, byte-compare safe, and zero duplicate skill collisions.
pub fn sync_harness(home: &Path, lean: bool) -> Result<SyncReport, String> {
    let gemini_cfg = home.join(".gemini").join("config");
    let plugins_root = gemini_cfg.join("plugins");
    let main_plugin_dir = plugins_root.join("oh-my-agy");
    let bridge_plugin_dir = plugins_root.join(BRIDGE_PLUGIN_NAME);
    let bridge_skills_root = bridge_plugin_dir.join("skills");

    let plugin_files_synced = sync_local_plugin(home)?;

    // Ensure oh-my-agy-harness plugin manifest exists so agy discovers all bridged skills & /commands.
    let manifest = format!(
        "{{\n  \"name\": \"{}\",\n  \"displayName\": \"8sync & ECC Harness Bridge\",\n  \"version\": \"{}\",\n  \"description\": \"Auto-synced 8sync/OMP skills, ECC managed skills, and /eccx-*, /ecc-*, /agy-team, /hq-* slash commands for Antigravity CLI (managed by oh-my-agy sync).\"\n}}\n",
        BRIDGE_PLUGIN_NAME,
        env!("CARGO_PKG_VERSION")
    );
    let _ = write_if_changed(&bridge_plugin_dir.join("plugin.json"), &manifest)?;

    // Avoid colliding with built-in/global/main-plugin skills.
    let mut reserved = collect_existing_skill_names(&gemini_cfg.join("skills"));
    reserved.extend(collect_existing_skill_names(&main_plugin_dir.join("skills")));

    let mut kept_slugs = BTreeSet::new();
    let mut omp_skills_count = 0usize;
    let mut ecc_skills_count = 0usize;
    let mut commands_bridged = 0usize;

    // 1. Bridge ~/.omp/skills/<slug>/SKILL.md
    let omp_skills_dir = home.join(".omp").join("skills");
    if let Ok(entries) = fs::read_dir(&omp_skills_dir) {
        let mut dirs: Vec<_> = entries.flatten().collect();
        dirs.sort_by_key(|e| e.file_name());
        for entry in dirs {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let slug = entry.file_name().to_string_lossy().to_string();
            if reserved.contains(&slug) || kept_slugs.contains(&slug) {
                continue;
            }
            let Ok(raw) = fs::read_to_string(path.join("SKILL.md")) else {
                continue;
            };
            let Some(normalized) = build_normalized_skill_md(&slug, &raw, &path) else {
                continue;
            };
            let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &normalized)?;
            kept_slugs.insert(slug);
            omp_skills_count += 1;
        }
    }

    // 2. Bridge ~/.omp/agent/managed-skills/<slug>/SKILL.md (unless --lean)
    if !lean {
        let ecc_skills_dir = home.join(".omp").join("agent").join("managed-skills");
        if let Ok(entries) = fs::read_dir(&ecc_skills_dir) {
            let mut dirs: Vec<_> = entries.flatten().collect();
            dirs.sort_by_key(|e| e.file_name());
            for entry in dirs {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let slug = entry.file_name().to_string_lossy().to_string();
                if reserved.contains(&slug) || kept_slugs.contains(&slug) {
                    continue;
                }
                let Ok(raw) = fs::read_to_string(path.join("SKILL.md")) else {
                    continue;
                };
                let Some(normalized) = build_normalized_skill_md(&slug, &raw, &path) else {
                    continue;
                };
                let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &normalized)?;
                kept_slugs.insert(slug);
                ecc_skills_count += 1;
            }
        }
    }

    // 3. Bridge ~/.omp/agent/commands/*.md + ~/.omp/commands/*.md -> skills/<slug>/SKILL.md
    let cmd_sources = [
        home.join(".omp").join("agent").join("commands"),
        home.join(".omp").join("commands"),
    ];
    for src_dir in &cmd_sources {
        let Ok(entries) = fs::read_dir(src_dir) else {
            continue;
        };
        let mut files: Vec<_> = entries.flatten().collect();
        files.sort_by_key(|e| e.file_name());
        for entry in files {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            if !is_valid_command_file(&fname) {
                continue;
            }
            let slug = fname[..fname.len() - 3].to_string();
            if reserved.contains(&slug) || kept_slugs.contains(&slug) {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else {
                continue;
            };
            let skill_md = build_command_skill_md(&slug, &raw);
            let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &skill_md)?;
            kept_slugs.insert(slug);
            commands_bridged += 1;
        }
    }

    // 4. Prune stale directories inside oh-my-agy-harness/skills/
    let mut stale_pruned = 0usize;
    if let Ok(entries) = fs::read_dir(&bridge_skills_root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !kept_slugs.contains(&name) && entry.path().is_dir() {
                if fs::remove_dir_all(entry.path()).is_ok() {
                    stale_pruned += 1;
                }
            }
        }
    }

    // 5. Bridge 8sync tier agents (~/.omp/agent/agents/*.md) -> plugins/oh-my-agy/agents/<name>.md
    let omp_agents_dir = home.join(".omp").join("agent").join("agents");
    let agy_agents_dir = main_plugin_dir.join("agents");
    let mut agents_bridged = 0usize;
    if omp_agents_dir.is_dir() && agy_agents_dir.is_dir() {
        for (list, write_access) in [(READONLY_TIER_AGENTS, false), (WRITE_TIER_AGENTS, true)] {
            for name in list {
                if NATIVE_OH_MY_AGY_AGENTS.contains(name) {
                    continue;
                }
                let src = omp_agents_dir.join(format!("{}.md", name));
                let Ok(raw) = fs::read_to_string(&src) else {
                    continue;
                };
                let converted = build_tier_agent_md(name, &raw, write_access);
                let dst = agy_agents_dir.join(format!("{}.md", name));
                let _ = write_if_changed(&dst, &converted)?;
                agents_bridged += 1;
            }
        }
    }

    Ok(SyncReport {
        omp_skills_count,
        ecc_skills_count,
        commands_bridged,
        stale_pruned,
        agents_bridged,
        plugin_files_synced,
        bridge_plugin_dir,
        lean,
    })
}

/// Inspect current bridged state for `oh-my-agy doctor`.
pub fn inspect_bridge(home: &Path) -> String {
    let plugins_root = home.join(".gemini").join("config").join("plugins");
    let bridge_skills = plugins_root.join(BRIDGE_PLUGIN_NAME).join("skills");
    if !bridge_skills.is_dir() {
        return "  • 8sync/OMP Harness Bridge: not configured (run `oh-my-agy sync`)".to_string();
    }
    let bridged_count = collect_existing_skill_names(&bridge_skills).len();
    let agents_count = fs::read_dir(plugins_root.join("oh-my-agy").join("agents"))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("md"))
                .count()
        })
        .unwrap_or(0);
    format!(
        "  ✓ 8sync/OMP Harness Bridge: {} bridged skills/commands (plugin `{}`), {} agents",
        bridged_count, BRIDGE_PLUGIN_NAME, agents_count
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_harness_bridges_skills_commands_and_agents_into_native_plugin() {
        let root = std::env::temp_dir().join(format!("oh-my-agy-bridge-{}", unix_nanos_now()));
        fs::create_dir_all(root.join(".omp/skills/hq-control")).unwrap();
        fs::write(
            root.join(".omp/skills/hq-control/SKILL.md"),
            "---\nname: hq-control\ndescription: Control HQ rooms\n---\n# HQ\n",
        )
        .unwrap();
        fs::write(root.join(".omp/skills/00-force-load.md"), "# force load").unwrap();

        fs::create_dir_all(root.join(".omp/agent/managed-skills/ecc-tdd")).unwrap();
        fs::write(
            root.join(".omp/agent/managed-skills/ecc-tdd/SKILL.md"),
            "---\nname: ecc-tdd\ndescription: TDD workflow\n---\n# TDD\n",
        )
        .unwrap();

        fs::create_dir_all(root.join(".omp/agent/commands")).unwrap();
        fs::write(
            root.join(".omp/agent/commands/agy-team.md"),
            "---\nname: agy-team\ndescription: \"Multi-terminal workflow\"\nargument-hint: \"<goal>\"\n---\n# /agy-team\nRun $ARGUMENTS\n",
        )
        .unwrap();
        // Duplicate of existing skill should be skipped
        fs::write(
            root.join(".omp/agent/commands/hq-control.md"),
            "---\nname: hq-control\ndescription: duplicate\n---\n",
        )
        .unwrap();
        fs::write(root.join(".omp/agent/commands/cpa.md.bak-1111"), "bak").unwrap();

        fs::create_dir_all(root.join(".omp/agent/agents")).unwrap();
        fs::write(
            root.join(".omp/agent/agents/coder-strong.md"),
            "---\nname: coder-strong\ndescription: \"Strong coder\"\n---\nDo hard work.\n",
        )
        .unwrap();
        fs::write(
            root.join(".omp/agent/agents/critic.md"),
            "---\nname: critic\ndescription: \"Read-only critic\"\n---\nReview diff.\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".gemini/config/plugins/oh-my-agy/agents")).unwrap();

        let rep = sync_harness(&root, false).unwrap();
        assert_eq!(rep.omp_skills_count, 1);
        assert_eq!(rep.ecc_skills_count, 1);
        assert_eq!(rep.commands_bridged, 1);
        assert_eq!(rep.agents_bridged, 2);

        let skills_root = root.join(".gemini/config/plugins/oh-my-agy-harness/skills");
        assert!(root
            .join(".gemini/config/plugins/oh-my-agy-harness/plugin.json")
            .is_file());
        let bridged_skill = fs::read_to_string(skills_root.join("hq-control/SKILL.md")).unwrap();
        assert!(bridged_skill.contains("name: hq-control"));
        assert!(bridged_skill.contains("8sync Harness Skill"));
        let bridged_cmd = fs::read_to_string(skills_root.join("agy-team/SKILL.md")).unwrap();
        assert!(bridged_cmd.contains("name: agy-team"));
        assert!(bridged_cmd.contains("Antigravity CLI (`/agy-team`)"));

        let critic_agent = fs::read_to_string(
            root.join(".gemini/config/plugins/oh-my-agy/agents/critic.md"),
        )
        .unwrap();
        assert!(critic_agent.contains("subagent: true"));
        assert!(!critic_agent.contains("edit_file"));

        let coder_agent = fs::read_to_string(
            root.join(".gemini/config/plugins/oh-my-agy/agents/coder-strong.md"),
        )
        .unwrap();
        assert!(coder_agent.contains("edit_file"));

        let _ = fs::remove_dir_all(&root);
    }
}
