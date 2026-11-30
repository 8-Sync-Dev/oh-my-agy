use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{parse_json, to_json_pretty, JsonValue};
use crate::time_util::unix_nanos_now;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Compact,
    Dashboard,
    Powerline,
    Minimal,
}

impl Theme {
    pub fn as_str(&self) -> &'static str {
        match self {
            Theme::Compact => "compact",
            Theme::Dashboard => "dashboard",
            Theme::Powerline => "powerline",
            Theme::Minimal => "minimal",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "compact" => Some(Theme::Compact),
            "dashboard" => Some(Theme::Dashboard),
            "powerline" => Some(Theme::Powerline),
            "minimal" => Some(Theme::Minimal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BudgetConfig {
    pub session_usd: Option<f64>,
    pub daily_usd: Option<f64>,
    pub weekly_usd: Option<f64>,
    pub monthly_usd: Option<f64>,
    pub warn_pct: f64,
    pub hard_stop: bool,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            session_usd: Some(2.0),
            daily_usd: Some(10.0),
            weekly_usd: Some(50.0),
            monthly_usd: Some(150.0),
            warn_pct: 80.0,
            hard_stop: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HookConfig {
    pub inline_budget_alerts: bool,
    pub show_turn_footer: bool,
    pub show_session_welcome: bool,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            inline_budget_alerts: true,
            show_turn_footer: false,
            show_session_welcome: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DisplayConfig {
    pub stack_with_default: bool,
    pub enable_title: bool,
    pub show_subagent_cost: bool,
    pub show_today_cost: bool,
    pub show_context: bool,
    pub show_quota: bool,
    pub show_git: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            stack_with_default: true,
            enable_title: true,
            show_subagent_cost: true,
            show_today_cost: true,
            show_context: true,
            show_quota: true,
            show_git: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OhMyAgyConfig {
    pub theme: Theme,
    pub budgets: BudgetConfig,
    pub hooks: HookConfig,
    pub display: DisplayConfig,
}

impl Default for OhMyAgyConfig {
    fn default() -> Self {
        Self {
            theme: Theme::Compact,
            budgets: BudgetConfig::default(),
            hooks: HookConfig::default(),
            display: DisplayConfig::default(),
        }
    }
}

pub fn home_dir() -> PathBuf {
    for key in ["HOME", "USERPROFILE"] {
        if let Some(val) = std::env::var_os(key) {
            if !val.is_empty() {
                return PathBuf::from(val);
            }
        }
    }
    if let (Some(drive), Some(path)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH"))
    {
        if !drive.is_empty() && !path.is_empty() {
            let mut combined = drive;
            combined.push(path);
            return PathBuf::from(combined);
        }
    }
    PathBuf::from(".")
}

pub fn resolve_data_dir(override_dir: Option<&Path>) -> PathBuf {
    if let Some(p) = override_dir {
        return p.to_path_buf();
    }
    if let Ok(env_dir) = std::env::var("OH_MY_AGY_HOME") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir()
        .join(".gemini")
        .join("antigravity-cli")
        .join("oh-my-agy")
}

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

fn opt_f64_to_json(v: Option<f64>) -> JsonValue {
    match v {
        Some(n) => JsonValue::Number(n),
        None => JsonValue::Null,
    }
}

fn json_to_opt_f64(v: Option<&JsonValue>, default: Option<f64>) -> Option<f64> {
    match v {
        None => default,
        Some(JsonValue::Null) => None,
        Some(JsonValue::Number(n)) if *n > 0.0 && n.is_finite() => Some(*n),
        Some(JsonValue::Number(_)) => None,
        _ => default,
    }
}

impl OhMyAgyConfig {
    pub fn to_json(&self) -> JsonValue {
        let mut budgets = BTreeMap::new();
        budgets.insert("session_usd".into(), opt_f64_to_json(self.budgets.session_usd));
        budgets.insert("daily_usd".into(), opt_f64_to_json(self.budgets.daily_usd));
        budgets.insert("weekly_usd".into(), opt_f64_to_json(self.budgets.weekly_usd));
        budgets.insert("monthly_usd".into(), opt_f64_to_json(self.budgets.monthly_usd));
        budgets.insert("warn_pct".into(), JsonValue::Number(self.budgets.warn_pct));
        budgets.insert("hard_stop".into(), JsonValue::Bool(self.budgets.hard_stop));

        let mut hooks = BTreeMap::new();
        hooks.insert(
            "inline_budget_alerts".into(),
            JsonValue::Bool(self.hooks.inline_budget_alerts),
        );
        hooks.insert(
            "show_turn_footer".into(),
            JsonValue::Bool(self.hooks.show_turn_footer),
        );
        hooks.insert(
            "show_session_welcome".into(),
            JsonValue::Bool(self.hooks.show_session_welcome),
        );

        let mut display = BTreeMap::new();
        display.insert(
            "stack_with_default".into(),
            JsonValue::Bool(self.display.stack_with_default),
        );
        display.insert(
            "enable_title".into(),
            JsonValue::Bool(self.display.enable_title),
        );
        display.insert(
            "show_subagent_cost".into(),
            JsonValue::Bool(self.display.show_subagent_cost),
        );
        display.insert(
            "show_today_cost".into(),
            JsonValue::Bool(self.display.show_today_cost),
        );
        display.insert(
            "show_context".into(),
            JsonValue::Bool(self.display.show_context),
        );
        display.insert("show_quota".into(), JsonValue::Bool(self.display.show_quota));
        display.insert("show_git".into(), JsonValue::Bool(self.display.show_git));

        let mut root = BTreeMap::new();
        root.insert(
            "theme".into(),
            JsonValue::String(self.theme.as_str().to_string()),
        );
        root.insert("budgets".into(), JsonValue::Object(budgets));
        root.insert("hooks".into(), JsonValue::Object(hooks));
        root.insert("display".into(), JsonValue::Object(display));
        JsonValue::Object(root)
    }

    pub fn from_json(v: &JsonValue) -> Self {
        let mut cfg = Self::default();
        if let Some(t) = v.get_str("theme").and_then(Theme::from_str) {
            cfg.theme = t;
        }
        if let Some(b) = v.get("budgets") {
            cfg.budgets.session_usd = json_to_opt_f64(b.get("session_usd"), cfg.budgets.session_usd);
            cfg.budgets.daily_usd = json_to_opt_f64(b.get("daily_usd"), cfg.budgets.daily_usd);
            cfg.budgets.weekly_usd = json_to_opt_f64(b.get("weekly_usd"), cfg.budgets.weekly_usd);
            cfg.budgets.monthly_usd = json_to_opt_f64(b.get("monthly_usd"), cfg.budgets.monthly_usd);
            if let Some(w) = b.get_f64("warn_pct") {
                cfg.budgets.warn_pct = w.clamp(1.0, 100.0);
            }
            if let Some(h) = b.get_bool("hard_stop") {
                cfg.budgets.hard_stop = h;
            }
        }
        if let Some(h) = v.get("hooks") {
            if let Some(x) = h.get_bool("inline_budget_alerts") {
                cfg.hooks.inline_budget_alerts = x;
            }
            if let Some(x) = h.get_bool("show_turn_footer") {
                cfg.hooks.show_turn_footer = x;
            }
            if let Some(x) = h.get_bool("show_session_welcome") {
                cfg.hooks.show_session_welcome = x;
            }
        }
        if let Some(d) = v.get("display") {
            if let Some(x) = d.get_bool("stack_with_default") {
                cfg.display.stack_with_default = x;
            }
            if let Some(x) = d.get_bool("enable_title") {
                cfg.display.enable_title = x;
            }
            if let Some(x) = d.get_bool("show_subagent_cost") {
                cfg.display.show_subagent_cost = x;
            }
            if let Some(x) = d.get_bool("show_today_cost") {
                cfg.display.show_today_cost = x;
            }
            if let Some(x) = d.get_bool("show_context") {
                cfg.display.show_context = x;
            }
            if let Some(x) = d.get_bool("show_quota") {
                cfg.display.show_quota = x;
            }
            if let Some(x) = d.get_bool("show_git") {
                cfg.display.show_git = x;
            }
        }
        cfg
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = config_path(data_dir);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match parse_json(&raw) {
            Ok(v) => Self::from_json(&v),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(data_dir)
            .map_err(|e| format!("failed to create {}: {}", data_dir.display(), e))?;
        let path = config_path(data_dir);
        let tmp = data_dir.join(format!(
            "config.json.tmp.{}.{}",
            std::process::id(),
            unix_nanos_now()
        ));
        let content = format!("{}\n", to_json_pretty(&self.to_json()));
        fs::write(&tmp, content)
            .map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
        fs::rename(&tmp, &path)
            .map_err(|e| format!("failed to replace {}: {}", path.display(), e))?;
        Ok(())
    }
}
