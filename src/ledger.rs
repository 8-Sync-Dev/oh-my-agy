use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{parse_json, to_json_pretty, JsonValue};
use crate::payload::{
    infer_group_and_window, project_basename, sort_quotas, HookPayload, QuotaBucket, StatusPayload,
    TranscriptStats,
};
use crate::time_util::{
    current_local_ym, last_n_days_ymds, today_local_ymd, unix_nanos_now, unix_secs_now,
};

#[derive(Debug, Clone, Default)]
pub struct SessionEntry {
    pub conversation_id: String,
    pub title: String,
    pub cwd: String,
    pub project: String,
    pub model: String,
    pub total_usd: f64,
    pub subagent_usd: f64,
    pub cost_is_authoritative: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub turns: u64,
    pub first_seen_ts: i64,
    pub updated_ts: i64,
    pub last_ymd: String,
    pub alert_stage: u8,
    pub quota_alerted: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DailyEntry {
    pub total_usd: f64,
    pub subagent_usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub sessions: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Ledger {
    pub sessions: BTreeMap<String, SessionEntry>,
    pub daily: BTreeMap<String, DailyEntry>,
    pub quotas: Vec<QuotaBucket>,
    pub quotas_updated_ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct PeriodSummary {
    pub total_usd: f64,
    pub subagent_usd: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub session_count: usize,
}

pub fn ledger_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ledger.json")
}

impl SessionEntry {
    fn to_json(&self) -> JsonValue {
        let mut m = BTreeMap::new();
        m.insert(
            "conversation_id".into(),
            JsonValue::String(self.conversation_id.clone()),
        );
        m.insert("title".into(), JsonValue::String(self.title.clone()));
        m.insert("cwd".into(), JsonValue::String(self.cwd.clone()));
        m.insert("project".into(), JsonValue::String(self.project.clone()));
        m.insert("model".into(), JsonValue::String(self.model.clone()));
        m.insert("total_usd".into(), JsonValue::Number(self.total_usd));
        m.insert("subagent_usd".into(), JsonValue::Number(self.subagent_usd));
        m.insert(
            "cost_is_authoritative".into(),
            JsonValue::Bool(self.cost_is_authoritative),
        );
        m.insert(
            "input_tokens".into(),
            JsonValue::Number(self.input_tokens as f64),
        );
        m.insert(
            "output_tokens".into(),
            JsonValue::Number(self.output_tokens as f64),
        );
        m.insert(
            "cache_read_tokens".into(),
            JsonValue::Number(self.cache_read_tokens as f64),
        );
        m.insert("turns".into(), JsonValue::Number(self.turns as f64));
        m.insert(
            "first_seen_ts".into(),
            JsonValue::Number(self.first_seen_ts as f64),
        );
        m.insert(
            "updated_ts".into(),
            JsonValue::Number(self.updated_ts as f64),
        );
        m.insert("last_ymd".into(), JsonValue::String(self.last_ymd.clone()));
        m.insert(
            "alert_stage".into(),
            JsonValue::Number(self.alert_stage as f64),
        );
        m.insert("quota_alerted".into(), JsonValue::Bool(self.quota_alerted));
        JsonValue::Object(m)
    }

    fn from_json(id: &str, v: &JsonValue) -> Self {
        Self {
            conversation_id: v.get_str("conversation_id").unwrap_or(id).to_string(),
            title: v.get_str("title").unwrap_or("").to_string(),
            cwd: v.get_str("cwd").unwrap_or("").to_string(),
            project: v.get_str("project").unwrap_or("").to_string(),
            model: v.get_str("model").unwrap_or("").to_string(),
            total_usd: v.get_f64("total_usd").unwrap_or(0.0).max(0.0),
            subagent_usd: v.get_f64("subagent_usd").unwrap_or(0.0).max(0.0),
            cost_is_authoritative: v.get_bool("cost_is_authoritative").unwrap_or(false),
            input_tokens: v.get_u64("input_tokens").unwrap_or(0),
            output_tokens: v.get_u64("output_tokens").unwrap_or(0),
            cache_read_tokens: v.get_u64("cache_read_tokens").unwrap_or(0),
            turns: v.get_u64("turns").unwrap_or(0),
            first_seen_ts: v.get("first_seen_ts").and_then(|x| x.as_i64()).unwrap_or(0),
            updated_ts: v.get("updated_ts").and_then(|x| x.as_i64()).unwrap_or(0),
            last_ymd: v.get_str("last_ymd").unwrap_or("").to_string(),
            alert_stage: v.get_u64("alert_stage").unwrap_or(0).min(255) as u8,
            quota_alerted: v.get_bool("quota_alerted").unwrap_or(false),
        }
    }
}

impl DailyEntry {
    fn to_json(&self) -> JsonValue {
        let mut m = BTreeMap::new();
        m.insert("total_usd".into(), JsonValue::Number(self.total_usd));
        m.insert("subagent_usd".into(), JsonValue::Number(self.subagent_usd));
        m.insert(
            "input_tokens".into(),
            JsonValue::Number(self.input_tokens as f64),
        );
        m.insert(
            "output_tokens".into(),
            JsonValue::Number(self.output_tokens as f64),
        );
        m.insert(
            "cache_read_tokens".into(),
            JsonValue::Number(self.cache_read_tokens as f64),
        );
        m.insert(
            "sessions".into(),
            JsonValue::Array(
                self.sessions
                    .iter()
                    .map(|s| JsonValue::String(s.clone()))
                    .collect(),
            ),
        );
        JsonValue::Object(m)
    }

    fn from_json(v: &JsonValue) -> Self {
        let sessions = v
            .get("sessions")
            .and_then(|a| a.as_arr())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            total_usd: v.get_f64("total_usd").unwrap_or(0.0).max(0.0),
            subagent_usd: v.get_f64("subagent_usd").unwrap_or(0.0).max(0.0),
            input_tokens: v.get_u64("input_tokens").unwrap_or(0),
            output_tokens: v.get_u64("output_tokens").unwrap_or(0),
            cache_read_tokens: v.get_u64("cache_read_tokens").unwrap_or(0),
            sessions,
        }
    }
}

impl Ledger {
    pub fn load(data_dir: &Path) -> Self {
        let path = ledger_path(data_dir);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(v) = parse_json(&raw) else {
            return Self::default();
        };
        let mut ledger = Self::default();
        if let Some(sobj) = v.get("sessions").and_then(|x| x.as_obj()) {
            for (k, sv) in sobj {
                ledger
                    .sessions
                    .insert(k.clone(), SessionEntry::from_json(k, sv));
            }
        }
        if let Some(dobj) = v.get("daily").and_then(|x| x.as_obj()) {
            for (k, dv) in dobj {
                ledger.daily.insert(k.clone(), DailyEntry::from_json(dv));
            }
        }
        if let Some(qarr) = v.get("quotas").and_then(|x| x.as_arr()) {
            for qv in qarr {
                let id = qv.get_str("id").unwrap_or("").to_string();
                if id.is_empty() {
                    continue;
                }
                let (ig, iw) = infer_group_and_window(&id);
                ledger.quotas.push(QuotaBucket {
                    id,
                    group: qv.get_str("group").map(|s| s.to_string()).unwrap_or(ig),
                    window: qv.get_str("window").map(|s| s.to_string()).unwrap_or(iw),
                    remaining_fraction: qv.get_f64("remaining_fraction").unwrap_or(0.0).clamp(0.0, 1.0),
                    reset_in_seconds: qv.get_u64("reset_in_seconds"),
                    reset_time: qv.get_str("reset_time").map(|s| s.to_string()),
                    disabled: qv.get_bool("disabled").unwrap_or(false),
                });
            }
            sort_quotas(&mut ledger.quotas);
        }
        ledger.quotas_updated_ts = v
            .get("quotas_updated_ts")
            .and_then(|x| x.as_i64())
            .unwrap_or(0);
        ledger
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(data_dir)
            .map_err(|e| format!("failed to create {}: {}", data_dir.display(), e))?;
        let path = ledger_path(data_dir);
        let tmp = data_dir.join(format!(
            "ledger.json.tmp.{}.{}",
            std::process::id(),
            unix_nanos_now()
        ));
        let mut sessions_map = BTreeMap::new();
        for (k, v) in &self.sessions {
            sessions_map.insert(k.clone(), v.to_json());
        }
        let mut daily_map = BTreeMap::new();
        for (k, v) in &self.daily {
            daily_map.insert(k.clone(), v.to_json());
        }
        let quotas_arr: Vec<JsonValue> = self
            .quotas
            .iter()
            .map(|q| {
                let mut m = BTreeMap::new();
                m.insert("id".into(), JsonValue::String(q.id.clone()));
                m.insert("group".into(), JsonValue::String(q.group.clone()));
                m.insert("window".into(), JsonValue::String(q.window.clone()));
                m.insert(
                    "remaining_fraction".into(),
                    JsonValue::Number(q.remaining_fraction),
                );
                if let Some(secs) = q.reset_in_seconds {
                    m.insert("reset_in_seconds".into(), JsonValue::Number(secs as f64));
                }
                if let Some(rt) = &q.reset_time {
                    m.insert("reset_time".into(), JsonValue::String(rt.clone()));
                }
                m.insert("disabled".into(), JsonValue::Bool(q.disabled));
                JsonValue::Object(m)
            })
            .collect();
        let mut root = BTreeMap::new();
        root.insert("version".into(), JsonValue::Number(2.0));
        root.insert("sessions".into(), JsonValue::Object(sessions_map));
        root.insert("daily".into(), JsonValue::Object(daily_map));
        root.insert("quotas".into(), JsonValue::Array(quotas_arr));
        root.insert(
            "quotas_updated_ts".into(),
            JsonValue::Number(self.quotas_updated_ts as f64),
        );
        let content = format!("{}\n", to_json_pretty(&JsonValue::Object(root)));
        fs::write(&tmp, content)
            .map_err(|e| format!("failed to write {}: {}", tmp.display(), e))?;
        fs::rename(&tmp, &path)
            .map_err(|e| format!("failed to replace {}: {}", path.display(), e))?;
        Ok(())
    }

    pub fn update_quotas(&mut self, mut quotas: Vec<QuotaBucket>) -> bool {
        if quotas.is_empty() {
            return false;
        }
        sort_quotas(&mut quotas);
        let changed = self.quotas.len() != quotas.len()
            || self
                .quotas
                .iter()
                .zip(quotas.iter())
                .any(|(a, b)| a.id != b.id || (a.remaining_fraction - b.remaining_fraction).abs() > 1e-4);
        self.quotas = quotas;
        self.quotas_updated_ts = unix_secs_now();
        changed
    }

    /// Updates ledger from live `statusLine` telemetry. Returns `true` if ledger changed.
    pub fn record_status(&mut self, p: &StatusPayload) -> bool {
        let mut dirty = false;
        if !p.quotas.is_empty() && self.update_quotas(p.quotas.clone()) {
            dirty = true;
        }
        if p.conversation_id.is_empty() {
            return dirty;
        }
        let now = unix_secs_now();
        let today = today_local_ymd();

        let is_new = !self.sessions.contains_key(&p.conversation_id);
        let entry = self
            .sessions
            .entry(p.conversation_id.clone())
            .or_insert_with(|| SessionEntry {
                conversation_id: p.conversation_id.clone(),
                first_seen_ts: now,
                updated_ts: now,
                last_ymd: today.clone(),
                ..Default::default()
            });
        if is_new {
            dirty = true;
        }

        if !p.conversation_title.is_empty() && entry.title != p.conversation_title {
            entry.title = p.conversation_title.clone();
            dirty = true;
        }
        if !p.cwd.is_empty() && entry.cwd != p.cwd {
            entry.cwd = p.cwd.clone();
            entry.project = project_basename(&p.cwd);
            dirty = true;
        }
        if !p.model_name.is_empty() && entry.model != p.model_name {
            entry.model = p.model_name.clone();
            dirty = true;
        }

        let mut delta_usd = 0.0;
        let mut delta_sub = 0.0;
        if p.has_cost {
            if !entry.cost_is_authoritative {
                entry.cost_is_authoritative = true;
                dirty = true;
            }
            if p.total_usd > entry.total_usd + 1e-9 {
                delta_usd = p.total_usd - entry.total_usd;
                entry.total_usd = p.total_usd;
                dirty = true;
            }
            if p.subagent_usd > entry.subagent_usd + 1e-9 {
                delta_sub = p.subagent_usd - entry.subagent_usd;
                entry.subagent_usd = p.subagent_usd;
                dirty = true;
            }
        }

        let delta_in = p.input_tokens.saturating_sub(entry.input_tokens);
        if delta_in > 0 {
            entry.input_tokens = p.input_tokens;
            dirty = true;
        }
        let delta_out = p.output_tokens.saturating_sub(entry.output_tokens);
        if delta_out > 0 {
            entry.output_tokens = p.output_tokens;
            dirty = true;
        }
        let delta_cache = p.cache_read_tokens.saturating_sub(entry.cache_read_tokens);
        if delta_cache > 0 {
            entry.cache_read_tokens = p.cache_read_tokens;
            dirty = true;
        }

        if dirty {
            entry.updated_ts = now;
            entry.last_ymd = today.clone();
            let day = self.daily.entry(today).or_default();
            day.total_usd += delta_usd;
            day.subagent_usd += delta_sub;
            day.input_tokens += delta_in;
            day.output_tokens += delta_out;
            day.cache_read_tokens += delta_cache;
            if !day.sessions.contains(&p.conversation_id) {
                day.sessions.push(p.conversation_id.clone());
            }
        }

        dirty
    }

    /// Updates ledger from a lifecycle hook + scanned `transcript.jsonl`.
    pub fn record_hook(&mut self, h: &HookPayload, stats: Option<&TranscriptStats>) -> bool {
        let mut dirty = false;
        if !h.quotas.is_empty() && self.update_quotas(h.quotas.clone()) {
            dirty = true;
        }
        if h.conversation_id.is_empty() {
            return dirty;
        }
        let now = unix_secs_now();
        let today = today_local_ymd();

        let is_new = !self.sessions.contains_key(&h.conversation_id);
        let entry = self
            .sessions
            .entry(h.conversation_id.clone())
            .or_insert_with(|| SessionEntry {
                conversation_id: h.conversation_id.clone(),
                first_seen_ts: now,
                updated_ts: now,
                last_ymd: today.clone(),
                ..Default::default()
            });
        if is_new {
            dirty = true;
        }

        if !h.cwd.is_empty() && entry.cwd != h.cwd {
            entry.cwd = h.cwd.clone();
            entry.project = project_basename(&h.cwd);
            dirty = true;
        }
        if !h.model_name.is_empty() && entry.model.is_empty() {
            entry.model = h.model_name.clone();
            dirty = true;
        }

        let mut delta_usd = 0.0;
        let mut delta_in = 0u64;
        let mut delta_out = 0u64;
        let mut delta_cache = 0u64;

        if let Some(st) = stats {
            if !st.last_model.is_empty() && entry.model != st.last_model {
                entry.model = st.last_model.clone();
                dirty = true;
            }
            if st.turns > entry.turns {
                entry.turns = st.turns;
                dirty = true;
            }
            if st.input_tokens > entry.input_tokens {
                delta_in = st.input_tokens - entry.input_tokens;
                entry.input_tokens = st.input_tokens;
                dirty = true;
            }
            if st.output_tokens > entry.output_tokens {
                delta_out = st.output_tokens - entry.output_tokens;
                entry.output_tokens = st.output_tokens;
                dirty = true;
            }
            if st.cache_read_tokens > entry.cache_read_tokens {
                delta_cache = st.cache_read_tokens - entry.cache_read_tokens;
                entry.cache_read_tokens = st.cache_read_tokens;
                dirty = true;
            }
            // Only apply estimated USD if authoritative statusLine cost isn't already recorded
            if !entry.cost_is_authoritative && st.estimated_usd > entry.total_usd + 1e-9 {
                delta_usd = st.estimated_usd - entry.total_usd;
                entry.total_usd = st.estimated_usd;
                dirty = true;
            }
        }

        if dirty {
            entry.updated_ts = now;
            entry.last_ymd = today.clone();
            let day = self.daily.entry(today).or_default();
            day.total_usd += delta_usd;
            day.input_tokens += delta_in;
            day.output_tokens += delta_out;
            day.cache_read_tokens += delta_cache;
            if !day.sessions.contains(&h.conversation_id) {
                day.sessions.push(h.conversation_id.clone());
            }
        }

        dirty
    }

    pub fn summary_today(&self) -> PeriodSummary {
        let today = today_local_ymd();
        self.summary_for_dates(&[today])
    }

    pub fn summary_last_days(&self, days: usize) -> PeriodSummary {
        let dates = last_n_days_ymds(days);
        self.summary_for_dates(&dates)
    }

    pub fn summary_current_month(&self) -> PeriodSummary {
        let prefix = current_local_ym();
        let dates: Vec<String> = self
            .daily
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        self.summary_for_dates(&dates)
    }

    pub fn summary_all(&self) -> PeriodSummary {
        let mut s = PeriodSummary {
            session_count: self.sessions.len(),
            ..Default::default()
        };
        for d in self.daily.values() {
            s.total_usd += d.total_usd;
            s.subagent_usd += d.subagent_usd;
            s.input_tokens += d.input_tokens;
            s.output_tokens += d.output_tokens;
            s.cache_read_tokens += d.cache_read_tokens;
        }
        s
    }

    fn summary_for_dates(&self, dates: &[String]) -> PeriodSummary {
        let mut s = PeriodSummary::default();
        let mut seen = std::collections::BTreeSet::new();
        for dkey in dates {
            if let Some(d) = self.daily.get(dkey) {
                s.total_usd += d.total_usd;
                s.subagent_usd += d.subagent_usd;
                s.input_tokens += d.input_tokens;
                s.output_tokens += d.output_tokens;
                s.cache_read_tokens += d.cache_read_tokens;
                for sid in &d.sessions {
                    seen.insert(sid.clone());
                }
            }
        }
        s.session_count = seen.len();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotent_delta_attribution_prevents_double_counting() {
        let mut ledger = Ledger::default();
        let p1 = StatusPayload {
            conversation_id: "c1".into(),
            cwd: "/tmp/demo".into(),
            model_name: "Gemini 4 Carbon".into(),
            input_tokens: 10_000,
            output_tokens: 2_000,
            total_usd: 0.25,
            subagent_usd: 0.05,
            has_cost: true,
            ..Default::default()
        };
        assert!(ledger.record_status(&p1));
        // Repeated identical statusLine render must be a no-op
        assert!(!ledger.record_status(&p1));
        assert!((ledger.summary_today().total_usd - 0.25).abs() < 1e-9);

        // Cost increases to 0.40 -> only +0.15 added to today
        let mut p2 = p1.clone();
        p2.total_usd = 0.40;
        p2.subagent_usd = 0.08;
        p2.input_tokens = 15_000;
        assert!(ledger.record_status(&p2));
        let sum = ledger.summary_today();
        assert!((sum.total_usd - 0.40).abs() < 1e-9);
        assert!((sum.subagent_usd - 0.08).abs() < 1e-9);
        assert_eq!(sum.input_tokens, 15_000);
        assert_eq!(sum.session_count, 1);
    }
}
