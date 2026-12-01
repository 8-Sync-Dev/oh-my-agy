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

/// Short plugin dir name (`~/.gemini/config/plugins/8sync/`) saves ~12 bytes per skill path in agy's prompt budget.
const BRIDGE_PLUGIN_NAME: &str = "8sync";
const LEGACY_BRIDGE_PLUGIN_NAME: &str = "oh-my-agy-harness";
const MAX_DESC_CHARS: usize = 115;

/// Tier-1 core 8sync skills that must ALWAYS appear in agy's `<skills>` prompt with zero context-budget eviction.
const TIER1_OMP_SKILLS: &[&str] = &[
    "8sync-cli",
    "agent-browser",
    "agent-desktop",
    "agy-team",
    "ai-microservice-design",
    "assp-skill",
    "autoresearch",
    "branch-sync",
    "deep-clean",
    "deep-research-web",
    "dream",
    "ego-zalo-advisor",
    "encore-deploy",
    "encore-eino-go",
    "explore-codebase",
    "feature",
    "full-flow",
    "gemini-research",
    "hq-control",
    "image-gen",
    "image-routing",
    "impeccable",
    "interview-super",
    "karpathy-guidelines",
    "kiri",
    "last30days",
    "locate-anything",
    "nextjs-app",
    "ponytail",
    "remote-compute",
    "research-paper",
    "rust-anything",
    "senior-frontend",
    "senior-security",
    "social-growth",
    "super-pdf",
    "taste-brutalist",
    "taste-minimalist",
    "taste-output",
    "taste-redesign",
    "taste-skill",
    "taste-soft",
    "tauri-v2",
    "trail",
    "youtube-agent-skill",
    "zai-vision",
];

/// Tier-1 high-frequency cross-stack ECC skills.
const TIER1_ECC_SKILLS: &[&str] = &[
    "api-design",
    "autonomous-loops",
    "backend-patterns",
    "code-review",
    "competitive-platform-analysis",
    "debugging-and-error-recovery",
    "deep-research",
    "diagnosing-bugs",
    "docker-patterns",
    "e2e-testing",
    "frontend-patterns",
    "gan-style-harness",
    "golang-patterns",
    "market-research",
    "postgres-patterns",
    "prompt-caching-strategy",
    "python-patterns",
    "react-patterns",
    "rust-patterns",
    "search-first",
    "security-review",
    "tdd-workflow",
    "typescript-patterns",
    "verification-loop",
    "vue-patterns",
];

/// Tier-1 non-prefixed slash commands from `~/.omp/agent/commands`.
const TIER1_EXACT_COMMANDS: &[&str] = &[
    "agy-team",
    "bot-all",
    "council",
    "grill-me",
    "grilling",
    "handoff",
    "implement",
    "implement-spec",
    "solo",
    "tech-world",
    "to-spec",
    "triage",
    "wayfinder",
    "ecc-build-fix",
    "ecc-code-review",
    "ecc-gan-build",
    "ecc-gan-design",
    "ecc-multi-backend",
    "ecc-multi-frontend",
    "ecc-multi-workflow",
    "ecc-plan",
    "ecc-pr",
    "ecc-refactor-clean",
    "ecc-santa-loop",
    "ecc-security-scan",
    "ecc-test-coverage",
];

fn is_tier1_command(slug: &str) -> bool {
    slug.starts_with("eccx-")
        || slug.starts_with("hq-")
        || slug.starts_with("cpa-")
        || slug.starts_with("yt-")
        || TIER1_EXACT_COMMANDS.contains(&slug)
}

#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub omp_skills_count: usize,
    pub ecc_skills_count: usize,
    pub commands_bridged: usize,
    pub catalog_indexed: usize,
    pub stale_pruned: usize,
    pub agents_bridged: usize,
    pub plugin_files_synced: usize,
    pub bridge_plugin_dir: PathBuf,
    pub mode: String,
}

impl SyncReport {
    pub fn format_summary(&self) -> String {
        let mut lines = vec![
            format!(
                "✓ Synced 8sync/OMP harness into Antigravity CLI ({} mode):",
                self.mode
            ),
            format!(
                "  • 8sync core skills (~/.omp/skills)   : {}",
                self.omp_skills_count
            ),
            format!(
                "  • ECC core skills                     : {}",
                self.ecc_skills_count
            ),
            format!(
                "  • Slash commands bridged (/cmd)       : {}",
                self.commands_bridged
            ),
            format!(
                "  • Specialist catalog indexed          : {} (via /ecc-skill-catalog)",
                self.catalog_indexed
            ),
            format!(
                "  • Tier subagents bridged              : {}",
                self.agents_bridged
            ),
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

const BUNDLED_PLUGIN_FILES: &[(&str, &str)] = &[
    ("plugin.json", include_str!("../plugins/oh-my-agy/plugin.json")),
    ("hooks.json", include_str!("../plugins/oh-my-agy/hooks.json")),
    ("rules/AGENTS.md", include_str!("../plugins/oh-my-agy/rules/AGENTS.md")),
    ("scripts/hook-runner.sh", include_str!("../plugins/oh-my-agy/scripts/hook-runner.sh")),
    ("assets/logo.svg", include_str!("../plugins/oh-my-agy/assets/logo.svg")),
    ("agents/architect-planner.md", include_str!("../plugins/oh-my-agy/agents/architect-planner.md")),
    ("agents/autopilot.md", include_str!("../plugins/oh-my-agy/agents/autopilot.md")),
    ("agents/bug-hunter.md", include_str!("../plugins/oh-my-agy/agents/bug-hunter.md")),
    ("agents/parallel-implementer.md", include_str!("../plugins/oh-my-agy/agents/parallel-implementer.md")),
    ("agents/verifier-qa.md", include_str!("../plugins/oh-my-agy/agents/verifier-qa.md")),
    ("skills/agent-clean/SKILL.md", include_str!("../plugins/oh-my-agy/skills/agent-clean/SKILL.md")),
    ("skills/agy-eco/SKILL.md", include_str!("../plugins/oh-my-agy/skills/agy-eco/SKILL.md")),
    ("skills/agy-ls/SKILL.md", include_str!("../plugins/oh-my-agy/skills/agy-ls/SKILL.md")),
    ("skills/cost-hud/SKILL.md", include_str!("../plugins/oh-my-agy/skills/cost-hud/SKILL.md")),
    ("skills/harness-sync/SKILL.md", include_str!("../plugins/oh-my-agy/skills/harness-sync/SKILL.md")),
    ("skills/harness-yolo/SKILL.md", include_str!("../plugins/oh-my-agy/skills/harness-yolo/SKILL.md")),
    ("skills/long-horizon/SKILL.md", include_str!("../plugins/oh-my-agy/skills/long-horizon/SKILL.md")),
    ("skills/workflow-fanout/SKILL.md", include_str!("../plugins/oh-my-agy/skills/workflow-fanout/SKILL.md")),
    ("skills/workflow-fanout/scripts/deep_audit_fix.py", include_str!("../plugins/oh-my-agy/skills/workflow-fanout/scripts/deep_audit_fix.py")),
    ("skills/workflow-fanout/scripts/map_reduce_implement.py", include_str!("../plugins/oh-my-agy/skills/workflow-fanout/scripts/map_reduce_implement.py")),
];

/// Sync bundled `plugins/oh-my-agy` from a local repo checkout if present,
/// falling back to the embedded `plugins/oh-my-agy` assets compiled into the binary.
pub fn sync_local_plugin(home: &Path) -> Result<usize, String> {
    let dst = home
        .join(".gemini")
        .join("config")
        .join("plugins")
        .join("oh-my-agy");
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
        let pj = src.join("plugin.json");
        if pj.is_file() {
            if let Ok(raw) = fs::read_to_string(&pj) {
                let ver_marker = format!("\"version\": \"{}\"", env!("CARGO_PKG_VERSION"));
                if raw.contains(&ver_marker) {
                    return copy_dir_recursive_if_changed(&src, &dst);
                }
            }
        }
    }
    let mut changed = 0usize;
    for (rel, content) in BUNDLED_PLUGIN_FILES {
        let mut target = dst.clone();
        for seg in rel.split('/') {
            target.push(seg);
        }
        if write_if_changed(&target, content)? {
            changed += 1;
        }
    }
    Ok(changed)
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

fn compact_desc(s: &str, max_chars: usize) -> String {
    let single: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max_chars {
        return single;
    }
    let cut: String = single.chars().take(max_chars.saturating_sub(1)).collect();
    if let Some(sp) = cut.rfind(' ') {
        if sp > max_chars / 2 {
            return format!("{}…", cut[..sp].trim_end_matches([',', ';', ':', '-', '·']));
        }
    }
    format!("{}…", cut)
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
    if file_name.starts_with('.') || !file_name.ends_with(".md") {
        return false;
    }
    let stem = &file_name[..file_name.len() - 3];
    !stem.is_empty() && !stem.contains(".bak") && !stem.ends_with(".new") && !stem.ends_with(".tmp")
}

const BOT_TEAM_MODEL_POLICY_NOTE: &str = "> **Model Policy & Bot-First Pure Chat**: Primary engines/models are **Claude (`Opus` planning/BA/review/debug, `Sonnet` coding/dev/fast, `Fable` deep arch)** and **`AGY` (`gemini-4-neon` / Claude via AGY)**. **`GLM` (`zai/glm-*`) is STRICTLY last-resort fallback ONLY when Claude & AGY hit `429` (`0%` quota remaining)** — NEVER select `GLM` by default! Coordinate bots via `hq.mjs` pure chat (`send`/`tag`/`task`/`team`) — do NOT open multi-pane split CLI terminals inside HQ Bot rooms.";

fn strip_default_glm_tokens(line: &str) -> String {
    let mut s = line.to_string();
    for pat in [
        ", `glm-5.4`",
        "`glm-5.4`, ",
        ", `glm-5.3`",
        "`glm-5.3`, ",
        ", `glm-5.3-flash`",
        "`glm-5.3-flash`, ",
        ", `glm-5.2`",
        "`glm-5.2`, ",
        ", `zai/glm-5.4`",
        ", `zai/glm-5.3`",
        " / glm-5.4",
        "glm-5.4 / ",
        " / glm-5.3",
        "glm-5.3 / ",
        " / glm-5.2",
        "glm-5.2 / ",
        " / zai/glm-5.3",
        "zai/glm-5.3 / ",
    ] {
        s = s.replace(pat, "");
    }
    s
}

fn sanitize_bridged_body(slug: &str, body: &str) -> String {
    let trimmed = body.trim_start_matches(['\r', '\n']);
    if !matches!(slug, "agy-team" | "hq-team") {
        return trimmed.to_string();
    }
    let filtered_lines: Vec<String> = trimmed
        .lines()
        .filter(|line| {
            let lower = line.to_lowercase();
            !(lower.contains("multiterm")
                && !lower.contains("never")
                && !lower.contains("do not")
                && !lower.contains("không"))
        })
        .map(|line| {
            let lower = line.to_lowercase();
            if lower.contains("429") || lower.contains("fallback") || lower.contains("last-resort") {
                line.to_string()
            } else {
                strip_default_glm_tokens(line)
            }
        })
        .collect();
    let cleaned = filtered_lines.join("\n");
    if cleaned.contains("Bot-First Pure Chat") && cleaned.contains("429") {
        cleaned
    } else {
        format!("{}\n\n{}", BOT_TEAM_MODEL_POLICY_NOTE, cleaned)
    }
}

fn build_normalized_skill_md(slug: &str, raw: &str, src_dir: &Path) -> Option<(String, String)> {
    let (desc, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (parse_fm_field(fm, "description")?, b),
        None => return None,
    };
    let short_desc = compact_desc(&desc, MAX_DESC_CHARS);
    let clean_src = src_dir.display().to_string().replace('\\', "/");
    let full_note = if desc.chars().count() > MAX_DESC_CHARS {
        format!("\n> Full scope: {}\n", desc.replace('\n', " "))
    } else {
        String::new()
    };
    let clean_body = sanitize_bridged_body(slug, body);
    let rendered = format!(
        "---\nname: {}\ndescription: {}\n---\n\n> **8sync Harness Skill (`{}`)**: Source `{}` (scripts/references live there).{}\n\n{}\n",
        slug,
        yaml_double_quoted(&short_desc),
        slug,
        clean_src,
        full_note,
        clean_body
    );
    Some((short_desc, rendered))
}

fn build_command_skill_md(slug: &str, raw: &str) -> (String, String) {
    let (desc, hint, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (
            parse_fm_field(fm, "description"),
            parse_fm_field(fm, "argument-hint"),
            b,
        ),
        None => (None, None, raw),
    };
    let raw_desc = desc.unwrap_or_else(|| format!("Run the /{} 8sync harness command workflow.", slug));
    let short_desc = compact_desc(&raw_desc, MAX_DESC_CHARS);
    let hint_line = hint
        .map(|h| format!(" Arguments: `{}`.", h))
        .unwrap_or_default();
    let clean_body = sanitize_bridged_body(slug, body);
    let rendered = format!(
        "---\nname: {}\ndescription: {}\n---\n\n> **Antigravity CLI (`/{}`)**: Treat text after `/{}` as `$ARGUMENTS`.{} Resolve `skill://<name>` at `~/.omp/skills/<name>/SKILL.md` or `~/.omp/agent/managed-skills/<name>/SKILL.md`, and `<ECC>` at `~/.cache/8sync/ecc/`.\n\n{}\n",
        slug,
        yaml_double_quoted(&short_desc),
        slug,
        slug,
        hint_line,
        clean_body
    );
    (short_desc, rendered)
}

fn build_tier_agent_md(name: &str, raw: &str, write_access: bool) -> String {
    let (desc, body) = match split_frontmatter(raw) {
        Some((fm, b)) => (parse_fm_field(fm, "description"), b),
        None => (None, raw),
    };
    let description = compact_desc(
        &desc.unwrap_or_else(|| format!("8sync {} tier subagent.", name)),
        140,
    );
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

/// Bridge 8sync/OMP skills, ECC skills, slash commands, and tier subagents into Antigravity CLI
/// as a native plugin (`~/.gemini/config/plugins/8sync/`).
/// - Default (`lean=false, all=false`): smart context-budget-fit mode (~155 Tier-1 core skills +
///   all `/eccx-*`, `/eccx-loop-*`, `/hq-*`, `/tech-world`, `/agy-team` + `ecc-skill-catalog` index)
///   so ZERO core skills are ever evicted by agy's `<skills>` context budget.
/// - `lean=true`: minimal mode (only Tier-1 8sync skills + `/eccx-*`/`/hq-*`/`/tech-world`/`/agy-team`).
/// - `all=true`: mount every single skill/command directly.
pub fn sync_harness_with_mode(home: &Path, lean: bool, all: bool) -> Result<SyncReport, String> {
    let gemini_cfg = home.join(".gemini").join("config");
    let plugins_root = gemini_cfg.join("plugins");
    let main_plugin_dir = plugins_root.join("oh-my-agy");
    let bridge_plugin_dir = plugins_root.join(BRIDGE_PLUGIN_NAME);
    let bridge_skills_root = bridge_plugin_dir.join("skills");

    // Clean up legacy v1.1.0 plugin folder (`oh-my-agy-harness`) so skills never double-register.
    let legacy_dir = plugins_root.join(LEGACY_BRIDGE_PLUGIN_NAME);
    if legacy_dir.is_dir() {
        let _ = fs::remove_dir_all(&legacy_dir);
    }

    let plugin_files_synced = sync_local_plugin(home)?;

    let manifest = format!(
        "{{\n  \"name\": \"{}\",\n  \"displayName\": \"8sync & ECC Harness\",\n  \"version\": \"{}\",\n  \"description\": \"Budget-fit 8sync/OMP core skills, /eccx-*, /eccx-loop-*, /tech-world, /agy-team, /hq-* commands & on-demand catalog for Antigravity CLI (managed by oh-my-agy sync).\"\n}}\n",
        BRIDGE_PLUGIN_NAME,
        env!("CARGO_PKG_VERSION")
    );
    let _ = write_if_changed(&bridge_plugin_dir.join("plugin.json"), &manifest)?;

    let mut reserved = collect_existing_skill_names(&gemini_cfg.join("skills"));
    reserved.extend(collect_existing_skill_names(&main_plugin_dir.join("skills")));

    let mut kept_slugs = BTreeSet::new();
    let mut catalog_lines: Vec<String> = Vec::new();
    let mut omp_skills_count = 0usize;
    let mut ecc_skills_count = 0usize;
    let mut commands_bridged = 0usize;

    // 1. ~/.omp/skills/<slug>/SKILL.md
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
            let skill_file = path.join("SKILL.md");
            let Ok(raw) = fs::read_to_string(&skill_file) else {
                continue;
            };
            let Some((short_desc, normalized)) = build_normalized_skill_md(&slug, &raw, &path) else {
                continue;
            };
            if all || TIER1_OMP_SKILLS.contains(&slug.as_str()) {
                let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &normalized)?;
                kept_slugs.insert(slug);
                omp_skills_count += 1;
            } else {
                catalog_lines.push(format!(
                    "- `{}` ({}): {}",
                    slug,
                    skill_file.display().to_string().replace('\\', "/"),
                    short_desc
                ));
            }
        }
    }

    // 2. ~/.omp/agent/managed-skills/<slug>/SKILL.md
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
            let skill_file = path.join("SKILL.md");
            let Ok(raw) = fs::read_to_string(&skill_file) else {
                continue;
            };
            let Some((short_desc, normalized)) = build_normalized_skill_md(&slug, &raw, &path) else {
                continue;
            };
            if all || (!lean && TIER1_ECC_SKILLS.contains(&slug.as_str())) {
                let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &normalized)?;
                kept_slugs.insert(slug);
                ecc_skills_count += 1;
            } else {
                catalog_lines.push(format!(
                    "- `{}` ({}): {}",
                    slug,
                    skill_file.display().to_string().replace('\\', "/"),
                    short_desc
                ));
            }
        }
    }

    // 3. ~/.omp/agent/commands/*.md + ~/.omp/commands/*.md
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
            let (short_desc, skill_md) = build_command_skill_md(&slug, &raw);
            if all || is_tier1_command(&slug) {
                let _ = write_if_changed(&bridge_skills_root.join(&slug).join("SKILL.md"), &skill_md)?;
                kept_slugs.insert(slug);
                commands_bridged += 1;
            } else {
                catalog_lines.push(format!(
                    "- `/{}` ({}): {}",
                    slug,
                    path.display().to_string().replace('\\', "/"),
                    short_desc
                ));
            }
        }
    }

    // 4. Write on-demand `ecc-skill-catalog` index for all specialist skills not mounted in Tier 1
    let catalog_indexed = catalog_lines.len();
    if !catalog_lines.is_empty() {
        let cat_slug = "ecc-skill-catalog".to_string();
        let cat_desc = compact_desc(
            &format!(
                "On-demand index of {} specialist 8sync/ECC skills & commands (Blender, Java/Kotlin, Go, Perl, OVH, ops runbooks).",
                catalog_indexed
            ),
            MAX_DESC_CHARS,
        );
        let cat_md = format!(
            "---\nname: ecc-skill-catalog\ndescription: {}\n---\n\n# 8sync & ECC Specialist Skill Catalog ({} entries)\n\nTo activate any specialist skill or command below, call `read_file` on its exact path and follow its instructions:\n\n{}\n",
            yaml_double_quoted(&cat_desc),
            catalog_indexed,
            catalog_lines.join("\n")
        );
        let _ = write_if_changed(&bridge_skills_root.join(&cat_slug).join("SKILL.md"), &cat_md)?;
        kept_slugs.insert(cat_slug);
    }

    // 5. Prune stale directories inside plugins/8sync/skills/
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

    // 6. Bridge 8sync tier agents (~/.omp/agent/agents/*.md) -> plugins/oh-my-agy/agents/<name>.md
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

    let mode = if all {
        "all"
    } else if lean {
        "lean"
    } else {
        "curated"
    }
    .to_string();

    Ok(SyncReport {
        omp_skills_count,
        ecc_skills_count,
        commands_bridged,
        catalog_indexed,
        stale_pruned,
        agents_bridged,
        plugin_files_synced,
        bridge_plugin_dir,
        mode,
    })
}

pub fn sync_harness(home: &Path, lean: bool) -> Result<SyncReport, String> {
    sync_harness_with_mode(home, lean, false)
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
        "  ✓ 8sync/OMP Harness Bridge: {} active skills/commands (plugin `{}`), {} agents",
        bridged_count, BRIDGE_PLUGIN_NAME, agents_count
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_harness_curates_tier1_and_indexes_specialist_catalog() {
        let root = std::env::temp_dir().join(format!("oh-my-agy-bridge-{}", unix_nanos_now()));
        fs::create_dir_all(root.join(".omp/skills/hq-control")).unwrap();
        fs::write(
            root.join(".omp/skills/hq-control/SKILL.md"),
            "---\nname: hq-control\ndescription: Control HQ rooms with a very long description that should be compacted neatly under one hundred fifteen characters so agy never evicts it from context\n---\n# HQ\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".omp/skills/niche-blender-tool")).unwrap();
        fs::write(
            root.join(".omp/skills/niche-blender-tool/SKILL.md"),
            "---\nname: niche-blender-tool\ndescription: Niche blender helper\n---\n# Blender\n",
        )
        .unwrap();

        fs::create_dir_all(root.join(".omp/agent/commands")).unwrap();
        fs::write(
            root.join(".omp/agent/commands/tech-world.md"),
            "---\nname: tech-world\ndescription: \"Read tech KB\"\n---\n# /tech-world\n",
        )
        .unwrap();
        fs::write(
            root.join(".omp/agent/commands/eccx-loop-ai-agent.md"),
            "---\nname: eccx-loop-ai-agent\ndescription: \"Loop AI Agent\"\n---\n# loop\n",
        )
        .unwrap();

        fs::create_dir_all(root.join(".omp/agent/agents")).unwrap();
        fs::write(
            root.join(".omp/agent/agents/critic.md"),
            "---\nname: critic\ndescription: \"Read-only critic\"\n---\nReview diff.\n",
        )
        .unwrap();
        fs::create_dir_all(root.join(".gemini/config/plugins/oh-my-agy/agents")).unwrap();

        let rep = sync_harness(&root, false).unwrap();
        assert_eq!(rep.omp_skills_count, 1);
        assert_eq!(rep.commands_bridged, 2);
        assert_eq!(rep.catalog_indexed, 1);
        assert_eq!(rep.agents_bridged, 1);

        let skills_root = root.join(".gemini/config/plugins/8sync/skills");
        assert!(skills_root.join("hq-control/SKILL.md").is_file());
        assert!(skills_root.join("tech-world/SKILL.md").is_file());
        assert!(skills_root.join("eccx-loop-ai-agent/SKILL.md").is_file());
        assert!(!skills_root.join("niche-blender-tool/SKILL.md").exists());
        let catalog = fs::read_to_string(skills_root.join("ecc-skill-catalog/SKILL.md")).unwrap();
        assert!(catalog.contains("niche-blender-tool"));

        let main_plugin = root.join(".gemini/config/plugins/oh-my-agy");
        assert!(main_plugin.join("skills/agent-clean/SKILL.md").is_file());
        assert!(main_plugin.join("skills/agy-eco/SKILL.md").is_file());
        assert!(main_plugin.join("skills/agy-ls/SKILL.md").is_file());
        let rules_md = fs::read_to_string(main_plugin.join("rules/AGENTS.md")).unwrap();
        assert!(rules_md.contains("Zero-Litter Scratch Rule"));
        assert!(rules_md.contains("/agy-eco"));
        assert!(rules_md.contains("Model Policy & Bot-First Coordination Rule"));
        assert!(rules_md.contains("429"));
        assert!(rules_md.contains("Bot-First Pure Chat"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bundled_skills_respect_115_char_desc_budget_and_enforce_claude_agy_bot_first_policy() {
        for (rel, content) in BUNDLED_PLUGIN_FILES {
            if rel.starts_with("skills/") && rel.ends_with("/SKILL.md") {
                let (fm, _) = split_frontmatter(content)
                    .unwrap_or_else(|| panic!("missing frontmatter in {}", rel));
                let desc = parse_fm_field(fm, "description")
                    .unwrap_or_else(|| panic!("missing description in {}", rel));
                assert!(
                    desc.chars().count() <= MAX_DESC_CHARS,
                    "{} description exceeds {} chars ({}): {}",
                    rel,
                    MAX_DESC_CHARS,
                    desc.chars().count(),
                    desc
                );
            }
            if rel.ends_with(".md") {
                assert!(
                    !content.to_lowercase().contains("multiterm"),
                    "{} must never contain MultiTerm instructions",
                    rel
                );
            }
        }

        // Verify agy-team bridging strips GLM default examples, strips MultiTerm, compacts desc <= 115, and injects policy
        let root = std::env::temp_dir().join(format!("oh-my-agy-team-bridge-{}", unix_nanos_now()));
        fs::create_dir_all(root.join(".omp/agent/commands")).unwrap();
        fs::create_dir_all(root.join(".omp/agent/agents")).unwrap();
        fs::write(
            root.join(".omp/agent/commands/agy-team.md"),
            "---\nname: agy-team\ndescription: \"Phỏng vấn chọn đội hình đa CLI (AGY + OMP + Codex) & model theo độ phức tạp task, rồi tạo/điều phối nhóm bot thật qua hq.mjs\"\n---\nUse --model (ví dụ `opus`, `fable`, `sonnet`, `glm-5.4`, `gpt-5.4`).\nMultiTerm split pane launch.\n",
        )
        .unwrap();
        fs::write(
            root.join(".omp/agent/agents/coder.md"),
            "---\nname: coder\ndescription: \"Mid-tier coder\"\nmodel: \"anthropic/claude-sonnet-5-5:medium, zai/glm-5.3:medium\"\n---\nCode feature.\n",
        )
        .unwrap();

        let rep = sync_harness(&root, false).unwrap();
        assert_eq!(rep.commands_bridged, 1);

        let bridged_team = fs::read_to_string(
            root.join(".gemini/config/plugins/8sync/skills/agy-team/SKILL.md"),
        )
        .unwrap();
        let (fm, _) = split_frontmatter(&bridged_team).unwrap();
        let team_desc = parse_fm_field(fm, "description").unwrap();
        assert!(team_desc.chars().count() <= MAX_DESC_CHARS);
        assert!(!bridged_team.contains("glm-5.4"));
        assert!(!bridged_team.to_lowercase().contains("multiterm"));
        assert!(bridged_team.contains("Bot-First Pure Chat"));
        assert!(bridged_team.contains("429"));

        let bridged_coder = fs::read_to_string(
            root.join(".gemini/config/plugins/oh-my-agy/agents/coder.md"),
        )
        .unwrap();
        assert!(!bridged_coder.contains("zai/glm"));
        assert!(!bridged_coder.contains("model:"));

        let _ = fs::remove_dir_all(&root);
    }
}
