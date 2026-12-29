use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Counts {
    input: u64,
    output: u64,
    cached: u64,
    subagents: u64,
    unpriced: u64,
    cost: f64,
    runs: u64,
}

impl Counts {
    fn add(&mut self, c: &Self, prev: &Self) {
        self.input = self.input.saturating_add(c.input.saturating_sub(prev.input));
        self.output = self.output.saturating_add(c.output.saturating_sub(prev.output));
        self.cached = self.cached.saturating_add(c.cached.saturating_sub(prev.cached));
        self.subagents = self.subagents.saturating_add(c.subagents.saturating_sub(prev.subagents));
        self.unpriced = self.unpriced.saturating_add(c.unpriced.saturating_sub(prev.unpriced));
        self.cost += (c.cost - prev.cost).max(0.0);
        self.runs += 1;
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Ledger {
    day: u64,
    seen: HashSet<String>,
    tasks: HashMap<String, Counts>,
    projects: HashMap<String, Counts>,
    total: Counts,
}
fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Ledger {
    pub fn load(file: &PathBuf) -> Self {
        fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    fn today(&mut self) {
        let day = crate::agent::store::now_ms() / 86400000;
        if day != self.day {
            self.day = day;
            self.seen.clear();
            self.tasks.clear();
            self.projects.clear();
            self.total = Counts::default();
        }
    }

    pub fn summary(&mut self, p: &Value) -> Value {
        self.today();
        json!({"total":self.total,"project":self.projects.get(p["project"].as_str().unwrap_or("")).cloned().unwrap_or_default()})
    }

    pub fn record(&mut self, p: &Value, file: &PathBuf) -> Option<bool> {
        let (run, project) = (p["run"].as_str()?, p["project"].as_str()?);
        if !digest(run) || !digest(project) {
            return None;
        }
        let counts: Counts = serde_json::from_value(p["counts"].clone()).ok()?;
        if !counts.cost.is_finite() || !(0.0..1e9).contains(&counts.cost) {
            return None;
        }
        self.today();
        if self.seen.contains(run) {
            return Some(false);
        }
        let mut next = self.clone();
        next.seen.insert(run.to_owned());
        let prev = if let Some(task) = p["task"].as_str().filter(|s| digest(s)) {
            next.tasks.insert(task.to_owned(), counts.clone()).unwrap_or_default()
        } else {
            Counts::default()
        };
        next.total.add(&counts, &prev);
        next.projects.entry(project.to_owned()).or_default().add(&counts, &prev);
        let tmp = file.with_extension("tmp");
        let mut out =
            fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&tmp).ok()?;
        serde_json::to_writer(&mut out, &next).ok()?;
        fs::rename(&tmp, file).ok()?;
        *self = next;
        Some(true)
    }
}
