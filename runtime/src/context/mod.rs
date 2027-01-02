//! Workspace understanding: file index, project detection, instructions, and context retrieval.

pub mod graph;
pub mod ignores;
pub mod index;
pub mod instructions;
pub mod project;
pub mod repomap;
pub mod retrieve;
pub mod semantic;
pub mod symbols;

use index::{Changes, Index, IndexStats};
use instructions::Instruction;
use project::ProjectInfo;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub struct Workspace {
    pub index: Index,
    pub project: ProjectInfo,
    pub instructions: Vec<Instruction>,
    /// Built on first use and dropped when files change.
    graph: OnceLock<Arc<graph::ProjectGraph>>,
    /// Where the graph is saved between runs (`<dataDir>/graphs/<root hash>.json`); unset: not saved.
    pub graph_file: Option<PathBuf>,
}

/// Writes `bytes` through a temporary file of its own, so two writers never mix their output.
fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstructionSummary {
    pub source: String,
    pub scope: instructions::Scope,
    pub dir: String,
    pub bytes: usize,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary<'a> {
    pub project: &'a ProjectInfo,
    pub stats: &'a IndexStats,
    pub instructions: Vec<InstructionSummary>,
    pub excludes: &'a [String],
}

impl Workspace {
    pub fn open(root: &Path, excludes: &[String]) -> Result<Self, String> {
        Self::open_progress(root, excludes, &|_, _| {})
    }

    /// Like `open`, calling `progress(files seen, files parsed)` while it scans.
    pub fn open_progress(root: &Path, excludes: &[String], progress: &dyn Fn(usize, usize)) -> Result<Self, String> {
        Self::open_cached(root, excludes, progress, None)
    }

    pub fn open_cached(root: &Path, excludes: &[String], progress: &dyn Fn(usize, usize), data_dir: Option<&Path>) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|e| format!("cannot open workspace {}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err(format!("{} is not a directory", root.display()));
        }
        let mut index = Index::new(root, excludes)?;
        if let Some(d) = data_dir {
            let key = crate::tools::fingerprint(&index.root().to_string_lossy());
            index.refresh_cached(&d.join("symbols").join(format!("v1-{key:016x}.json")), progress);
        } else {
            index.refresh_with(progress);
        }

        let mut ws = Self { project: ProjectInfo::default(), instructions: Vec::new(), index, graph: OnceLock::new(), graph_file: None };
        ws.reload_metadata();
        Ok(ws)
    }

    fn reload_metadata(&mut self) {
        self.project = project::detect(&self.index);
        self.instructions = instructions::load(&self.index);
    }

    pub fn refresh(&mut self) {
        self.index.refresh();
        self.graph = OnceLock::new();
        self.reload_metadata();
    }

    /// The project graph for the current index: the saved copy when it still matches, else built.
    pub fn graph(&self) -> Arc<graph::ProjectGraph> {
        self.graph.get_or_init(|| Arc::new(graph::ProjectGraph::load_or_build(&self.index, self.graph_file.as_deref()))).clone()
    }

    /// Finds what changed on disk since the last scan (edits, new and deleted files) and indexes it.
    /// Returns the changed root-relative paths.
    pub fn rescan(&mut self) -> Vec<String> {
        let found = self.index.changes();
        self.apply(&found)
    }

    /// Indexes what `Index::changes` found, which needs only a read lock on the workspace. Changes
    /// of another root (a workspace opened in between) are dropped.
    pub fn apply(&mut self, found: &Changes) -> Vec<String> {
        if found.root != self.index.root() {
            return Vec::new();
        }
        if found.overflow {
            self.refresh();
            return found.paths.iter().filter_map(|p| index::relative(&found.root, p)).collect();
        }
        self.index.seen_dirs(found);
        self.changed(&found.paths)
    }

    pub fn files_changed(&mut self, paths: &[PathBuf]) -> usize {
        self.changed(paths).len()
    }

    fn changed(&mut self, paths: &[PathBuf]) -> Vec<String> {
        let changed = self.index.update(paths);
        if changed.is_empty() {
            return changed;
        }
        let any = |f: &dyn Fn(&str) -> bool| changed.iter().any(|p| f(p.rsplit('/').next().unwrap_or(p)));
        // New ignore rules apply to files that did not change themselves.
        if any(&ignores::is_ignore_file) {
            self.refresh();
            return changed;
        }
        self.graph = OnceLock::new();
        if any(&|name| {
            instructions::INSTRUCTION_FILES.iter().any(|f| f.ends_with(name))
                || matches!(name, "package.json" | "Cargo.toml" | "pyproject.toml" | "go.mod")
        }) {
            self.reload_metadata();
        }
        changed
    }

    pub fn summary(&self) -> Summary<'_> {
        Summary {
            project: &self.project,
            stats: self.index.stats(),
            instructions: self
                .instructions
                .iter()
                .map(|i| InstructionSummary {
                    source: i.source.clone(),
                    scope: i.scope,
                    dir: i.dir.clone(),
                    bytes: i.content.len(),
                    truncated: i.truncated,
                })
                .collect(),
            excludes: self.index.exclude_patterns(),
        }
    }
}
