//! Provider-independent tool registry. Every tool declares a schema, permission class, timeout,
//! and output limit; adapters translate `ToolSpec`s into each provider's tool-calling format.

pub mod ast;
pub mod browser;
pub mod edit;
pub mod exec;
pub mod fs;
pub mod git;
pub mod logs;
pub mod memory;
pub mod patch;
pub mod repomap;
pub mod schedule;
pub mod search;
pub mod shell_search;
pub mod stream;
pub mod system;
pub mod todos;
pub mod validate;
pub mod vector;
pub mod web;

use crate::context::Workspace;
use crate::provider::ToolSpec;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const MAX_OUTPUT_CHARS: usize = 60_000;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    Read,
    Write,
    Delete,
    Execute,
    Network,
    GitWrite,
    Install,
    /// Reads a file from outside the workspace (copying one in). The workspace's own rules do not
    /// cover it, so it asks in every mode that can write, and is refused in a read-only one.
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolRisk {
    ReadOnly,
    Mutating,
    Destructive,
}

impl From<Permission> for ToolRisk {
    fn from(permission: Permission) -> Self {
        match permission {
            Permission::Read => ToolRisk::ReadOnly,
            Permission::Write | Permission::GitWrite | Permission::Execute | Permission::Network | Permission::External => {
                ToolRisk::Mutating
            }
            Permission::Delete | Permission::Install => ToolRisk::Destructive,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolErrorKind {
    InvalidInput,
    NotFound,
    Forbidden,
    Ambiguous,
    NoMatch,
    Stale,
    Conflict,
    Timeout,
    /// A momentary OS error (interrupted, would block, timed out); the same call may succeed.
    Transient,
    Cancelled,
    Failed,
    Io,
}

/// How the agent should react to a failed tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorClass {
    /// Transient. The same call may succeed; read-only calls are retried automatically.
    Retryable,
    /// Will fail again as it is. Change the approach.
    Fatal,
    /// The input or the workspace state is wrong. Fix the request first.
    UserError,
    /// Blocked by the permission policy or the user. Do not retry.
    PolicyViolation,
}

impl ToolErrorKind {
    pub fn class(self) -> ErrorClass {
        use ToolErrorKind as K;
        match self {
            K::Transient | K::Timeout => ErrorClass::Retryable,
            K::Forbidden => ErrorClass::PolicyViolation,
            K::InvalidInput | K::NotFound | K::Ambiguous | K::NoMatch | K::Stale | K::Conflict => ErrorClass::UserError,
            K::Cancelled | K::Failed | K::Io => ErrorClass::Fatal,
        }
    }
}

/// Attempts per read-only call when its error is retryable (the first try included).
pub const TOOL_ATTEMPTS: u32 = 3;

/// Wait before retry `attempt` (1-based): 200 ms, 400 ms, 800 ms, … plus up to 100 ms of jitter.
pub fn retry_backoff(attempt: u32, jitter_ms: u64) -> Duration {
    Duration::from_millis((200u64 << attempt.saturating_sub(1).min(6)) + jitter_ms % 100)
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct ToolError {
    pub kind: ToolErrorKind,
    pub message: String,
}

impl ToolError {
    pub fn new(kind: ToolErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
    pub fn invalid(m: impl Into<String>) -> Self {
        Self::new(ToolErrorKind::InvalidInput, m)
    }
    pub fn io(e: std::io::Error, what: &str) -> Self {
        use std::io::ErrorKind as E;
        let kind = match e.kind() {
            E::NotFound => ToolErrorKind::NotFound,
            E::Interrupted | E::WouldBlock | E::TimedOut => ToolErrorKind::Transient,
            _ => ToolErrorKind::Io,
        };
        Self::new(kind, format!("{what}: {e}"))
    }
}

pub type ToolResult = Result<Value, ToolError>;

/// A file the agent changed, kept so changes can be shown as diffs and undone (see `checkpoint`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub diff: String,
    /// Set when the user kept (accepted) or reverted this change in the review panel.
    #[serde(default)]
    pub settled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub id: usize,
    pub tool: String,
    pub task_id: Option<String>,
    pub changes: Vec<FileChange>,
    pub undone: bool,
    /// Old, settled operations lose their file contents when the log is saved; they can no longer be undone.
    #[serde(default)]
    pub expired: bool,
}

/// Operations whose contents stay on disk; older settled ones are expired when the log is saved.
const MAX_KEPT_OPERATIONS: usize = 500;
const CHECKPOINT_VERSION: u32 = 1;

#[derive(Default)]
pub struct EditLog {
    /// One entry per tool call that changed files, oldest first. Ids are indexes.
    pub operations: Vec<Operation>,
    /// Where the log is saved after every change, so checkpoints survive a restart.
    pub file: Option<PathBuf>,
    /// True when the on-disk log exists but could not be read. `save` then leaves that file alone.
    corrupt: bool,
}

#[derive(Serialize, Deserialize)]
struct Checkpoints {
    version: u32,
    operations: Vec<Operation>,
}

impl EditLog {
    pub fn push(&mut self, tool: &str, task_id: Option<String>, changes: Vec<FileChange>) -> usize {
        let id = self.operations.len();
        self.operations.push(Operation { id, tool: tool.into(), task_id, changes, undone: false, expired: false });
        id
    }

    /// Loads the saved log for one workspace. A missing file gives an empty log. An existing
    /// unreadable or corrupt file also gives an empty in-memory log, and `save` will not overwrite it.
    pub fn open(file: PathBuf) -> Self {
        let parsed = match std::fs::read(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self { operations: Vec::new(), file: Some(file), corrupt: false },
            Err(_) => return Self { operations: Vec::new(), file: Some(file), corrupt: true },
            Ok(b) => serde_json::from_slice::<Checkpoints>(&b)
                .ok()
                .filter(|c| c.version <= CHECKPOINT_VERSION && c.operations.iter().enumerate().all(|(i, o)| o.id == i)),
        };
        match parsed {
            Some(c) => Self { operations: c.operations, file: Some(file), corrupt: false },
            None => Self { operations: Vec::new(), file: Some(file), corrupt: true },
        }
    }

    /// Expires old settled operations and returns a snapshot to serialize and write after releasing
    /// the `EditLog` lock, avoiding blocking disk I/O while holding the mutex.
    pub fn prepare_save(&mut self) -> Option<(PathBuf, Vec<Operation>)> {
        if self.corrupt {
            return None;
        }
        let file = self.file.clone()?;
        let cut = self.operations.len().saturating_sub(MAX_KEPT_OPERATIONS);
        for op in self.operations[..cut].iter_mut().filter(|o| !o.expired && (o.undone || o.changes.iter().all(|c| c.settled))) {
            op.expired = true;
            for c in &mut op.changes {
                (c.before, c.after) = (None, None);
            }
        }
        Some((file, self.operations.clone()))
    }

    /// Writes a previously prepared checkpoint snapshot atomically. Failures are non-fatal.
    pub fn write_snapshot(file: &Path, operations: Vec<Operation>) {
        let Ok(b) = serde_json::to_vec(&Checkpoints { version: CHECKPOINT_VERSION, operations }) else {
            return;
        };
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = file.parent().unwrap_or(Path::new("."));
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("edits");
        let tmp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
        if std::fs::write(&tmp, b).and_then(|()| std::fs::rename(&tmp, file)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Net unsettled change to one file across all agent operations, for the review panel.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingFile {
    pub path: String,
    pub original: Option<String>,
    pub current: Option<String>,
    pub added: usize,
    pub removed: usize,
    pub operations: Vec<usize>,
}

/// Every pending change, of every task (tests; the server calls `pending_for`).
#[cfg(test)]
pub fn pending(log: &EditLog) -> Vec<PendingFile> {
    pending_for(log, None)
}

/// Whether an operation belongs to a task: made by the task itself or by one of its subagents
/// (`<task>-sub<n>`, nested ones too). Operations of no task (the client's own tool calls) belong to none.
fn owned_by(op: &Operation, task: &str) -> bool {
    op.task_id.as_deref().is_some_and(|t| t == task || t.strip_prefix(task).is_some_and(|rest| rest.starts_with("-sub")))
}

/// `pending`, limited to the operations of one task and its subagents when `task` is set, so a
/// chat tab reviews only what its own task changed.
pub fn pending_for(log: &EditLog, task: Option<&str>) -> Vec<PendingFile> {
    let mut out: Vec<PendingFile> = Vec::new();
    for op in log.operations.iter().filter(|o| !o.undone && !o.expired && task.is_none_or(|t| owned_by(o, t))) {
        for ch in op.changes.iter().filter(|c| !c.settled) {
            match out.iter_mut().find(|p| p.path == ch.path) {
                Some(p) => {
                    p.current = ch.after.clone();
                    p.operations.push(op.id);
                }
                None => out.push(PendingFile {
                    path: ch.path.clone(),
                    original: ch.before.clone(),
                    current: ch.after.clone(),
                    added: 0,
                    removed: 0,
                    operations: vec![op.id],
                }),
            }
        }
    }
    out.retain(|p| p.original != p.current);
    for p in &mut out {
        let diff = similar::TextDiff::from_lines(p.original.as_deref().unwrap_or(""), p.current.as_deref().unwrap_or(""));
        for c in diff.iter_all_changes() {
            match c.tag() {
                similar::ChangeTag::Insert => p.added += 1,
                similar::ChangeTag::Delete => p.removed += 1,
                similar::ChangeTag::Equal => {}
            }
        }
    }
    out
}

fn settle(log: &mut EditLog, path: &str, ops: &[usize]) {
    for op in log.operations.iter_mut().filter(|o| ops.contains(&o.id)) {
        op.changes.iter_mut().filter(|c| c.path == path).for_each(|c| c.settled = true);
    }
}

/// Keeps the agent's changes to `paths` (all pending files when `None`): they leave the review list.
/// With `task`, only that task's changes (see `pending_for`).
pub fn keep(ctx: &ToolCtx, paths: Option<&[String]>, task: Option<&str>) -> Vec<String> {
    let mut kept = Vec::new();
    let snap = {
        let mut log = ctx.edits.lock().expect("edit log lock");
        for p in pending_for(&log, task) {
            if paths.is_none_or(|ps| ps.contains(&p.path)) {
                settle(&mut log, &p.path, &p.operations);
                kept.push(p.path);
            }
        }
        log.prepare_save()
    };
    if let Some((file, ops)) = snap {
        EditLog::write_snapshot(&file, ops);
    }
    kept
}

/// Restores pending files to their content before the agent touched them. A file that changed
/// on disk after the agent's last write is left alone and reported as a conflict. With `task`,
/// only that task's changes (see `pending_for`).
pub fn revert(ctx: &ToolCtx, paths: Option<&[String]>, task: Option<&str>) -> ToolResult {
    let targets: Vec<PendingFile> = pending_for(&ctx.edits.lock().expect("edit log lock"), task)
        .into_iter()
        .filter(|p| paths.is_none_or(|ps| ps.contains(&p.path)))
        .collect();
    let mut changes = Vec::new();
    let mut reverted = Vec::new();
    let mut conflicts = Vec::new();
    for p in &targets {
        let (abs, rel) = ctx.resolve_review(&p.path)?;
        let disk = std::fs::read_to_string(&abs).ok();
        if disk == p.current {
            changes.push(edit::Change { abs, rel, before: disk, after: p.original.clone() });
            reverted.push(p);
        } else {
            conflicts.push(json!({ "path": p.path, "reason": "file changed after the agent's last edit; left as is" }));
        }
    }
    ctx.seen.lock().expect("seen lock").retain(|k, _| !reverted.iter().any(|p| &p.path == k));
    if !changes.is_empty() {
        let r = edit::commit(ctx, "revert", changes)?;
        let snap = {
            let mut log = ctx.edits.lock().expect("edit log lock");
            let rev_op = r["operation"].as_u64().map(|o| o as usize);
            for p in &reverted {
                let mut ops = p.operations.clone();
                ops.extend(rev_op);
                settle(&mut log, &p.path, &ops);
            }
            log.prepare_save()
        };
        if let Some((file, ops)) = snap {
            EditLog::write_snapshot(&file, ops);
        }
    }
    Ok(json!({ "reverted": reverted.iter().map(|p| &p.path).collect::<Vec<_>>(), "conflicts": conflicts }))
}

/// Reverts one operation without touching later user edits: a file is restored only if its
/// current content still equals what the operation wrote. Other files are reported as conflicts.
pub fn undo(ctx: &ToolCtx, id: usize) -> ToolResult {
    let op = {
        let log = ctx.edits.lock().expect("edit log lock");
        let op = log.operations.get(id).ok_or_else(|| ToolError::new(ToolErrorKind::NotFound, format!("no operation {id}")))?;
        if op.undone {
            return Err(ToolError::new(ToolErrorKind::Conflict, format!("operation {id} was already undone")));
        }
        if op.expired {
            return Err(ToolError::new(ToolErrorKind::Conflict, format!("operation {id} is too old to undo")));
        }
        op.clone()
    };
    let mut restored = Vec::new();
    let mut conflicts = Vec::new();
    let mut changes = Vec::new();
    for ch in op.changes.iter().rev() {
        let (abs, rel) = ctx.resolve_review(&ch.path)?;
        let current = std::fs::read_to_string(&abs).ok();
        if current == ch.after {
            changes.push(edit::Change { abs, rel, before: current, after: ch.before.clone() });
            restored.push(ch.path.clone());
        } else {
            conflicts.push(json!({ "path": ch.path, "reason": "file changed after this operation; left as is" }));
        }
    }
    // The undo itself is not stale-checked: we just compared against the exact content written.
    ctx.seen.lock().expect("seen lock").retain(|k, _| !restored.contains(k));
    let res = if changes.is_empty() { json!({ "changed": [] }) } else { edit::commit(ctx, &format!("undo {id}"), changes)? };
    let snap = {
        let mut log = ctx.edits.lock().expect("edit log lock");
        // Neither the undone change nor the undo itself is left for review.
        let undo_op = res["operation"].as_u64().map(|o| o as usize);
        for path in &restored {
            settle(&mut log, path, &[id]);
            if let Some(u) = undo_op {
                settle(&mut log, path, &[u]);
            }
        }
        if conflicts.is_empty() {
            log.operations[id].undone = true;
        }
        log.prepare_save()
    };
    if let Some((file, ops)) = snap {
        EditLog::write_snapshot(&file, ops);
    }
    Ok(json!({ "operation": id, "restored": restored, "conflicts": conflicts, "changed": res["changed"] }))
}

pub fn fingerprint(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The path with `.` and `..` resolved, without touching the file system. A symlink is not followed,
/// so a path that merely looks inside the workspace is still judged by where it points.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn current_uid() -> Option<u32> {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn getuid() -> u32;
        }
        // SAFETY: getuid takes no pointer and only reads the process user id.
        Some(unsafe { getuid() })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

pub fn user_owns_path(path: &Path) -> bool {
    user_owns(path)
}

fn user_owns(path: &Path) -> bool {
    // Follow the path: a symlink the user created can still point at a folder they do not own.
    let Ok(meta) = std::fs::metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        current_uid() == Some(meta.uid())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

fn has_git_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Normal(s) if s.to_str().is_some_and(|n| n.eq_ignore_ascii_case(".git"))))
}

fn system_path(path: &Path) -> bool {
    const ROOTS: &[&str] =
        &["/etc", "/usr", "/bin", "/sbin", "/System", "/Library", "/private/etc", "/private/var/db", "/dev", "/proc", "/sys", "/boot"];
    path == Path::new("/") || ROOTS.iter().any(|root| path.starts_with(root))
}

/// Whether `raw` names a path outside the workspace: `~/...`, an absolute path elsewhere, a path
/// climbing out with `..`, or a symlink resolving outside the workspace.
pub fn outside_source(root: &Path, raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() {
        return false;
    }
    let home = raw
        .strip_prefix("~/")
        .or_else(|| (raw == "~").then_some(""))
        .and_then(|rest| std::env::var_os("HOME").map(|h| if rest.is_empty() { PathBuf::from(h) } else { PathBuf::from(h).join(rest) }));
    let joined = home.unwrap_or_else(|| {
        let p = Path::new(raw);
        if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
    });
    let norm = lexical(&joined);
    if !norm.starts_with(root) {
        return true;
    }
    if let Ok(canon) = norm.canonicalize()
        && !canon.starts_with(root)
    {
        return true;
    }
    false
}

/// Sensitive user credential paths outside the workspace (SSH keys, cloud credentials, netrc, etc.)
/// that should always require explicit per-call user approval even if outside reads were allowed
/// for the session.
pub fn sensitive_outside_path(root: &Path, raw: &str) -> bool {
    if !outside_source(root, raw) {
        return false;
    }
    let raw = raw.trim();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let expanded = raw
        .strip_prefix("~/")
        .and_then(|rest| home.as_ref().map(|h| h.join(rest)))
        .unwrap_or_else(|| {
            let p = Path::new(raw);
            if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
        });
    let norm = expanded.canonicalize().unwrap_or_else(|_| lexical(&expanded));
    if let Some(h) = home {
        let h_norm = h.canonicalize().unwrap_or(h);
        const SENSITIVE_HOME: &[&str] = &[
            ".ssh",
            ".aws",
            ".gnupg",
            ".kube",
            ".docker/config.json",
            ".netrc",
            ".git-credentials",
            ".npmrc",
            ".pypirc",
            ".config/gh",
            ".config/gcloud",
            ".azure",
            ".cargo/credentials",
            ".cargo/credentials.toml",
            ".claude/.credentials.json",
        ];
        if SENSITIVE_HOME.iter().any(|s| norm.starts_with(h_norm.join(s))) {
            return true;
        }
    }
    matches!(norm.to_str(), Some("/etc/shadow" | "/etc/master.passwd" | "/private/etc/master.passwd"))
}

pub struct ToolCtx {
    pub root: PathBuf,
    pub workspace: Arc<RwLock<Option<Workspace>>>,
    pub cancel: CancellationToken,
    /// Content fingerprints of files as the agent last saw them (read or wrote).
    pub seen: Arc<Mutex<HashMap<String, u64>>>,
    pub edits: Arc<Mutex<EditLog>>,
    pub task_id: Option<String>,
    /// Auto mode, and the user turned on Allow outside edit. Write tools then accept a path
    /// outside the workspace when the user owns the workspace and the file.
    pub allow_outside_edit: bool,
}

impl ToolCtx {
    /// Resolves a model-supplied path inside the workspace. Rejects traversal, absolute paths outside
    /// the root, and symlink escapes. `.git` internals are never accessible.
    pub fn resolve(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        let raw = raw.trim();
        if raw.is_empty() || raw.contains('\0') {
            return Err(ToolError::invalid("path must be a non-empty string"));
        }
        let p = Path::new(raw);
        let rel_input = if p.is_absolute() {
            p.strip_prefix(&self.root).map_err(|_| ToolError::new(ToolErrorKind::Forbidden, format!("{raw} is outside the workspace")))?
        } else {
            p
        };
        let mut parts: Vec<&str> = Vec::new();
        for c in rel_input.components() {
            match c {
                Component::Normal(s) => parts.push(s.to_str().ok_or_else(|| ToolError::invalid("path is not valid UTF-8"))?),
                Component::CurDir => {}
                _ => return Err(ToolError::new(ToolErrorKind::Forbidden, format!("{raw}: '..' and root components are not allowed"))),
            }
        }
        let rel = parts.join("/");
        if parts.first().is_some_and(|p| p.eq_ignore_ascii_case(".git")) {
            return Err(ToolError::new(ToolErrorKind::Forbidden, "the .git directory is not accessible to tools"));
        }
        let abs = self.root.join(&rel);
        // A dangling symlink is invisible to `exists`, so check the link itself before walking ancestors.
        if abs.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            let target = std::fs::read_link(&abs).map_err(|e| ToolError::io(e, raw))?;
            let joined = if target.is_absolute() { target } else { abs.parent().unwrap_or(&self.root).join(target) };
            let existing = joined.ancestors().find(|a| a.symlink_metadata().is_ok()).unwrap_or(&self.root);
            let canon = existing.canonicalize().unwrap_or_else(|_| lexical(&joined));
            if !canon.starts_with(&self.root) {
                return Err(ToolError::new(ToolErrorKind::Forbidden, format!("{raw} resolves outside the workspace")));
            }
            self.reject_git(&canon)?;
        }
        // Canonicalize the deepest existing ancestor so symlinks cannot point outside the root.
        let existing = abs.ancestors().find(|a| a.symlink_metadata().is_ok()).unwrap_or(&self.root);
        let canon = match existing.canonicalize() {
            Ok(c) => c,
            Err(_) if existing.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) => self.root.clone(),
            Err(e) => return Err(ToolError::io(e, raw)),
        };
        if !canon.starts_with(&self.root) {
            return Err(ToolError::new(ToolErrorKind::Forbidden, format!("{raw} resolves outside the workspace")));
        }
        self.reject_git(&canon)?;
        Ok((abs, if rel.is_empty() { ".".into() } else { rel }))
    }

    fn reject_git(&self, path: &Path) -> Result<(), ToolError> {
        if let Ok(rel) = path.strip_prefix(&self.root)
            && rel
                .components()
                .next()
                .is_some_and(|c| matches!(c, Component::Normal(s) if s.to_str().is_some_and(|n| n.eq_ignore_ascii_case(".git"))))
        {
            return Err(ToolError::new(ToolErrorKind::Forbidden, "the .git directory is not accessible to tools"));
        }
        Ok(())
    }

    /// A path an edit tool may write. Inside the workspace this is `resolve`. With Allow outside
    /// edit, a path outside is accepted when the user owns the workspace and the file.
    pub fn resolve_write(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        match self.resolve(raw) {
            Ok(v) => Ok(v),
            Err(e) if self.allow_outside_edit && e.kind == ToolErrorKind::Forbidden => self.resolve_outside_write(raw),
            Err(e) => Err(e),
        }
    }

    /// Like `resolve_write`, for a file that should already exist. A bare name still matches one
    /// indexed workspace file.
    pub fn resolve_write_existing(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        let (abs, rel) = self.resolve_write(raw)?;
        if abs.exists() || Path::new(&rel).is_absolute() {
            return Ok((abs, rel));
        }
        self.resolve_existing(raw)
    }

    /// Undo and revert: an outside path already in the edit log can be restored even after the
    /// toggle is off, still only when the user owns the workspace and the file.
    pub fn resolve_review(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        match self.resolve(raw) {
            Ok(v) => Ok(v),
            Err(e) if e.kind == ToolErrorKind::Forbidden => self.resolve_outside_write(raw).or(Err(e)),
            Err(e) => Err(e),
        }
    }

    fn resolve_outside_write(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        let raw = raw.trim();
        if raw.is_empty() || raw.contains('\0') {
            return Err(ToolError::invalid("path must be a non-empty string"));
        }
        let forbidden = |m: String| ToolError::new(ToolErrorKind::Forbidden, m);
        if !user_owns(&self.root) {
            return Err(forbidden("outside edits need a workspace you own".into()));
        }
        let home = raw.strip_prefix("~/").and_then(|rest| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)));
        let given = home.unwrap_or_else(|| {
            let p = Path::new(raw);
            if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) }
        });
        let joined = lexical(&given);
        if joined.starts_with(&self.root) {
            return self.resolve(raw);
        }
        if has_git_dir(&joined) {
            return Err(forbidden("the .git directory is not accessible to tools".into()));
        }
        if joined.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) && joined.canonicalize().is_err() {
            return Err(forbidden(format!("{raw} is a dangling symlink")));
        }
        let exists = joined.symlink_metadata().is_ok();
        let anchor = if exists {
            joined.clone()
        } else {
            joined
                .ancestors()
                .nth(1)
                .filter(|p| p.symlink_metadata().is_ok())
                .ok_or_else(|| ToolError::new(ToolErrorKind::NotFound, format!("{raw}: the parent folder does not exist")))?
                .to_path_buf()
        };
        if !exists && !anchor.is_dir() {
            return Err(ToolError::new(ToolErrorKind::NotFound, format!("{raw}: the parent folder does not exist")));
        }
        let canon = anchor.canonicalize().map_err(|e| ToolError::io(e, raw))?;
        if system_path(&canon) || has_git_dir(&canon) {
            return Err(forbidden(format!("{raw} is outside the paths outside edits may change")));
        }
        if !user_owns(&canon) {
            return Err(forbidden(format!("{raw} is not owned by you")));
        }
        let target = if exists {
            joined.canonicalize().map_err(|e| ToolError::io(e, raw))?
        } else {
            let name = joined.file_name().ok_or_else(|| ToolError::invalid("path must name a file"))?;
            canon.join(name)
        };
        if system_path(&target) || has_git_dir(&target) || (exists && !user_owns(&target)) {
            return Err(forbidden(format!("{raw} is not owned by you")));
        }
        Ok((target.clone(), target.display().to_string()))
    }

    /// Like `resolve`, but a missing path that names exactly one indexed file by its trailing
    /// components (e.g. `Grid.vue` for `src/components/Grid.vue`) resolves to that file.
    pub fn resolve_existing(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        let (abs, rel) = self.resolve(raw)?;
        if abs.exists() {
            return Ok((abs, rel));
        }
        let suffix = format!("/{rel}");
        let hits: Vec<String> = self
            .with_workspace(|w| w.index.files().filter(|f| f.rel.ends_with(&suffix)).take(6).map(|f| f.rel.clone()).collect())
            .unwrap_or_default();
        match hits.as_slice() {
            [one] => self.resolve(one),
            [] => Ok((abs, rel)),
            many => Err(ToolError::new(
                ToolErrorKind::Ambiguous,
                format!("{rel} matches several files; use the full path: {}", many.join(", ")),
            )),
        }
    }

    /// The path of something to read. Reads have no limits: besides workspace paths, it takes absolute
    /// paths, `~/` paths, and paths that climb out with `..`. Writes always go through `resolve`.
    /// Returns the real path and a label: relative in the workspace, absolute elsewhere.
    pub fn resolve_read(&self, raw: &str) -> Result<(PathBuf, String), ToolError> {
        let raw = raw.trim();
        let home = raw.strip_prefix("~/").and_then(|rest| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)));
        if home.is_none() {
            match self.resolve_existing(raw) {
                Err(e) if e.kind == ToolErrorKind::Forbidden => {}
                other => return other,
            }
        }
        let abs = lexical(&home.unwrap_or_else(|| self.root.join(raw)));
        let label = abs.display().to_string();
        Ok((abs, label))
    }

    /// Like `resolve`, but for the source of a copy or a move: the file may also live outside the
    /// workspace (an absolute path, or one that climbs out with `..`). Returns the real path, a
    /// label for messages, and whether it is outside. Writes always go through `resolve`, so the
    /// destination of every edit stays inside the workspace.
    pub fn resolve_source(&self, raw: &str) -> Result<(PathBuf, String, bool), ToolError> {
        let raw = raw.trim();
        if raw.is_empty() || raw.contains('\0') {
            return Err(ToolError::invalid("path must be a non-empty string"));
        }
        let given = Path::new(raw);
        let joined = if given.is_absolute() { given.to_path_buf() } else { self.root.join(given) };
        if lexical(&joined).starts_with(&self.root) {
            // Inside: the workspace rules apply (including the `.git` refusal), on the normal form so
            // `src/../a.txt` resolves while `..` out of the root stays forbidden.
            let rel = lexical(&joined).strip_prefix(&self.root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let (abs, rel) = self.resolve(&rel)?;
            if !abs.is_file() {
                return Err(ToolError::new(ToolErrorKind::NotFound, format!("{rel} is not a file")));
            }
            return Ok((abs.canonicalize().unwrap_or(abs), rel, false));
        }
        // Outside: real path, existing file. The call needs the user's approval (`Permission::External`).
        let abs = lexical(&joined).canonicalize().map_err(|e| ToolError::io(e, raw))?;
        if !abs.is_file() {
            return Err(ToolError::new(ToolErrorKind::NotFound, format!("{raw} is not a file")));
        }
        Ok((abs.clone(), abs.display().to_string(), true))
    }

    pub fn check_cancel(&self) -> Result<(), ToolError> {
        if self.cancel.is_cancelled() { Err(ToolError::new(ToolErrorKind::Cancelled, "cancelled")) } else { Ok(()) }
    }

    pub fn with_workspace<T>(&self, f: impl FnOnce(&Workspace) -> T) -> Result<T, ToolError> {
        let g = self.workspace.read().expect("workspace lock");
        g.as_ref().map(f).ok_or_else(|| ToolError::new(ToolErrorKind::Failed, "no workspace is open"))
    }

    pub fn mark_seen(&self, rel: &str, content: &str) {
        self.seen.lock().expect("seen lock").insert(rel.to_owned(), fingerprint(content));
    }

    pub fn reindex(&self, paths: Vec<PathBuf>) {
        if let Some(w) = self.workspace.write().expect("workspace lock").as_mut() {
            w.files_changed(&paths);
        }
    }
}

/// Repairs per call: each one fixes one field, so this bounds the work on a bad input.
const MAX_REPAIRS: usize = 32;

thread_local! {
    /// Input fields a tool could not use and dropped; `call` reports them with the result.
    static IGNORED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn take_ignored() -> Vec<String> {
    IGNORED.with(|i| std::mem::take(&mut *i.borrow_mut()))
}

/// Reads a tool's input into `T`, repairing the shapes models really send instead of failing:
/// another name for a field (`file` for `path`, `pattern` for `query`, `case` for `caseSensitive`),
/// a field the tool does not take (dropped and reported), one field sent under two of its names
/// (one kept, the other dropped and reported), JSON sent as a string, a single value for
/// a list, numbers and booleans as strings (and the reverse), `null` for an optional field, and a
/// bare value for a tool with one required field.
pub fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolError> {
    let mut input = normalize_input(input);
    let mut last = String::new();
    for _ in 0..MAX_REPAIRS {
        let e = match T::deserialize(&input) {
            Ok(v) => return Ok(v),
            Err(e) => e.to_string(),
        };
        if !(coerce(&mut input, &e) || repair::<T>(&mut input, &e)) {
            return Err(ToolError::invalid(format!("invalid input: {e}")));
        }
        last = e;
    }
    Err(ToolError::invalid(format!("invalid input: {last}")))
}

/// Keys a model wraps the real input in (`{"input": {...}}`, `{"arguments": "{...}"}`).
const WRAPPERS: &[&str] = &["input", "arguments", "args", "params", "parameters", "kwargs", "toolinput"];

/// The outer shape of a call's input: JSON sent as a string is read, `null` is `{}`, and a lone
/// wrapper key around the real object is removed.
pub fn normalize_input(v: Value) -> Value {
    match v {
        Value::Null => json!({}),
        Value::String(s) => match json_in(&s) {
            Some(inner) => normalize_input(inner),
            None => Value::String(s),
        },
        Value::Object(o) if o.len() == 1 && WRAPPERS.contains(&norm(o.keys().next().map(String::as_str).unwrap_or_default()).as_str()) => {
            let inner = o.values().next().cloned().unwrap_or(Value::Null);
            match inner {
                Value::Object(_) => normalize_input(inner),
                Value::String(ref s) if json_in(s).is_some_and(|j| j.is_object()) => normalize_input(inner),
                _ => Value::Object(o),
            }
        }
        other => other,
    }
}

/// A string that holds a JSON object or array.
pub(crate) fn json_in(s: &str) -> Option<Value> {
    let t = s.trim();
    if !(t.starts_with('{') && t.ends_with('}') || t.starts_with('[') && t.ends_with(']')) {
        return None;
    }
    serde_json::from_str::<Value>(t).ok().filter(|v| v.is_object() || v.is_array())
}

/// A field name for comparison: lower case, letters and digits only (`case_sensitive` = `caseSensitive`).
fn norm(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Names models use for the same input, in `norm` form. A name may be in more than one group;
/// the fields the tool takes decide which one applies.
const SYNONYMS: &[&[&str]] = &[
    &["path", "file", "filepath", "filename", "targetfile", "target", "uri", "relativepath", "absolutepath", "directory", "dir", "folder"],
    &["paths", "files", "filepaths", "filenames", "path"],
    &["query", "pattern", "regex", "search", "q", "term", "keyword", "searchterm", "needle", "text", "string"],
    &["glob", "include", "includes", "filepattern", "fileglob", "pathglob", "filter", "files"],
    &["content", "contents", "body", "data", "code", "filecontent", "newcontent", "text"],
    &["limit", "max", "maxresults", "count", "topk", "k", "n", "num", "maxcount", "size"],
    &["offset", "skip", "startindex"],
    &["casesensitive", "matchcase", "case", "sensitive"],
    &["start", "startline", "from", "linestart", "fromline", "begin", "firstline"],
    &["end", "endline", "to", "lineend", "toline", "lastline", "stop"],
    &["line", "linenumber", "lineno", "at", "beforeline"],
    &["name", "symbol", "identifier", "symbolname", "function", "functionname", "names"],
    &["command", "cmd", "script", "shell", "commandline"],
    &["cwd", "dir", "directory", "workdir", "workingdirectory", "folder"],
    &["url", "link", "href", "address"],
    &["edits", "changes", "edit", "replacements", "patches", "operations", "modifications"],
    &["oldtext", "oldstring", "old", "search", "find", "original", "before"],
    &["newtext", "newstring", "new", "replace", "replacement", "after"],
    &["message", "msg", "commitmessage"],
    &["searches", "queries", "patterns"],
    &["source", "src", "from", "sourcepath", "oldpath"],
    &["destination", "dest", "to", "targetpath", "newpath"],
];

/// Whether `given` is another name for the field `want`.
pub(crate) fn same_field(given: &str, want: &str) -> bool {
    let (g, w) = (norm(given), norm(want));
    g == w || SYNONYMS.iter().any(|grp| grp.contains(&g.as_str()) && grp.contains(&w.as_str()))
}

/// The names inside backticks after `marker` in a serde message (`expected one of `a`, `b``).
fn ticked(err: &str, marker: &str) -> Vec<String> {
    err.split_once(marker).map(|(_, rest)| rest.split('`').skip(1).step_by(2).map(str::to_owned).collect()).unwrap_or_default()
}

/// The object (the input or one nested in it) that holds `key`.
fn holder<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut serde_json::Map<String, Value>> {
    if v.as_object().is_some_and(|o| o.contains_key(key)) {
        return v.as_object_mut();
    }
    match v {
        Value::Object(o) => o.values_mut().find_map(|x| holder(x, key)),
        Value::Array(a) => a.iter_mut().find_map(|x| holder(x, key)),
        _ => None,
    }
}

/// The first object, outermost first, that lacks `want` but has another name for it.
fn synonym_holder<'a>(v: &'a mut Value, want: &str) -> Option<(&'a mut serde_json::Map<String, Value>, String)> {
    let found = v.as_object().and_then(|o| (!o.contains_key(want)).then(|| o.keys().find(|k| same_field(k, want)).cloned()).flatten());
    if let Some(k) = found {
        return v.as_object_mut().map(|o| (o, k));
    }
    match v {
        Value::Object(o) => o.values_mut().find_map(|x| synonym_holder(x, want)),
        Value::Array(a) => a.iter_mut().find_map(|x| synonym_holder(x, want)),
        _ => None,
    }
}

/// A path given to a tool that filters by glob: a folder covers what is under it.
fn path_glob(p: &str) -> String {
    let p = p.trim().trim_start_matches("./").trim_end_matches('/');
    let last = p.rsplit('/').next().unwrap_or(p);
    if p.is_empty() || p == "." {
        "**".into()
    } else if p.contains(['*', '?', '{', '[']) || last.contains('.') {
        p.into()
    } else {
        format!("{p}/**")
    }
}

/// One structural fix for the error serde reported; false when nothing applies.
fn repair<T: DeserializeOwned>(v: &mut Value, err: &str) -> bool {
    // A bare value (`"src/a.rs"`, `["a", "b"]`) for a tool that takes an object: it is the first required field.
    if !v.is_object() && err.contains("expected struct") || err.contains("expected a map") && !v.is_object() {
        let probe = T::deserialize(&json!({})).err().map(|e| e.to_string()).unwrap_or_default();
        if let Some(field) = ticked(&probe, "missing field").into_iter().next() {
            *v = json!({ field: std::mem::take(v) });
            return true;
        }
        return false;
    }
    if err.starts_with("unknown field") {
        let Some(key) = ticked(err, "unknown field").into_iter().next() else { return false };
        let expected = ticked(err, "expected");
        let Some(obj) = holder(v, &key) else { return false };
        let val = obj.remove(&key).unwrap_or(Value::Null);
        if let Some(to) = expected.iter().find(|w| !obj.contains_key(w.as_str()) && same_field(&key, w)) {
            obj.insert(to.clone(), val);
        } else if same_field(&key, "path") && expected.iter().any(|w| w == "glob") && !obj.contains_key("glob") && val.is_string() {
            obj.insert("glob".into(), json!(path_glob(val.as_str().unwrap_or_default())));
        } else {
            IGNORED.with(|i| i.borrow_mut().push(format!("`{key}` (not an input of this tool)")));
        }
        return true;
    }
    // One field under two names (`glob` and its alias `pattern`): one is dropped.
    if err.starts_with("duplicate field") {
        let Some(field) = ticked(err, "duplicate field").into_iter().next() else { return false };
        return drop_duplicate::<T>(v, &field);
    }
    if err.starts_with("missing field") {
        let Some(want) = ticked(err, "missing field").into_iter().next() else { return false };
        let Some((obj, from)) = synonym_holder(v, &want) else { return false };
        let val = obj.remove(&from).unwrap_or(Value::Null);
        obj.insert(want, val);
        return true;
    }
    // `null` for a field that takes no null: drop the nulls, so defaults apply.
    if err.starts_with("invalid type: null") {
        return drop_nulls(v);
    }
    // A list sent as one value, or as a JSON string: `"a.rs"` for `["a.rs"]`.
    if let Some((raw, want)) = err.strip_prefix("invalid type: string \"").and_then(|r| r.split_once("\", expected ")) {
        let list = want.starts_with("a sequence") || want.contains("tuple");
        let map = want.starts_with("struct") || want.starts_with("a map");
        return (list || map)
            && map_str(v, raw, &|s| match json_in(s) {
                Some(j) if j.is_array() == list => Some(j),
                _ if list => Some(json!([s])),
                _ => None,
            });
    }
    // A number or boolean where a string goes: `5` for `"5"`.
    for (prefix, close) in [
        ("invalid type: integer `", "`, expected a string"),
        ("invalid type: floating point `", "`, expected a string"),
        ("invalid type: boolean `", "`, expected a string"),
    ] {
        if let Some(raw) = err.strip_prefix(prefix).and_then(|r| r.split_once(close)).map(|(r, _)| r) {
            return map_scalar(v, raw);
        }
    }
    // One object where a list goes: `{...}` for `[{...}]`.
    if err.starts_with("invalid type: map, expected a sequence") {
        return wrap_first_map(v);
    }
    false
}

/// Every key of every object in `v`, with the JSON pointer of the object that holds it.
fn object_keys(v: &Value, at: &str, out: &mut Vec<(String, String)>) {
    let esc = |k: &str| k.replace('~', "~0").replace('/', "~1");
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                out.push((at.to_owned(), k.clone()));
                object_keys(x, &format!("{at}/{}", esc(k)), out);
            }
        }
        Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| object_keys(x, &format!("{at}/{i}"), out)),
        _ => {}
    }
}

/// Serde names only the field, not the alias that repeated it, so each key is tried: the one whose
/// removal ends the duplicate (without making a required field missing) is dropped and reported.
/// The field's own name is tried last, so it is the one kept.
fn drop_duplicate<T: DeserializeOwned>(v: &mut Value, field: &str) -> bool {
    let dup = format!("duplicate field `{field}`");
    let mut keys = Vec::new();
    object_keys(v, "", &mut keys);
    keys.sort_by_key(|(_, k)| k == field);
    for (at, key) in keys {
        let mut trial = v.clone();
        let Some(obj) = trial.pointer_mut(&at).and_then(Value::as_object_mut) else { continue };
        obj.remove(&key);
        let ended = match T::deserialize(&trial) {
            Ok(_) => true,
            Err(e) => {
                let e = e.to_string();
                !e.starts_with(&dup) && !e.starts_with("missing field")
            }
        };
        if ended {
            *v = trial;
            let note = if key == field {
                format!("`{key}` (given twice)")
            } else {
                format!("`{key}` (another name for `{field}`, which was also given)")
            };
            IGNORED.with(|i| i.borrow_mut().push(note));
            return true;
        }
    }
    false
}

fn drop_nulls(v: &mut Value) -> bool {
    match v {
        Value::Object(o) => {
            let before = o.len();
            o.retain(|_, x| !x.is_null());
            let inner = o.values_mut().fold(false, |hit, x| drop_nulls(x) | hit);
            o.len() != before || inner
        }
        Value::Array(a) => a.iter_mut().fold(false, |hit, x| drop_nulls(x) | hit),
        _ => false,
    }
}

/// A string as serde quotes it in a message (Rust debug form, without the outer quotes).
fn quoted(s: &str) -> String {
    let d = format!("{s:?}");
    d[1..d.len() - 1].to_owned()
}

/// Replaces the first string equal to `raw` (as quoted in the message) with what `f` makes of it.
fn map_str(v: &mut Value, raw: &str, f: &dyn Fn(&str) -> Option<Value>) -> bool {
    match v {
        Value::String(s) if quoted(s) == raw => match f(s) {
            Some(to) => {
                *v = to;
                true
            }
            None => false,
        },
        Value::Array(a) => a.iter_mut().any(|x| map_str(x, raw, f)),
        Value::Object(o) => o.values_mut().any(|x| map_str(x, raw, f)),
        _ => false,
    }
}

fn map_scalar(v: &mut Value, raw: &str) -> bool {
    match v {
        Value::Number(n) if n.to_string() == raw => {
            *v = Value::String(raw.to_owned());
            true
        }
        Value::Bool(b) if (if *b { "true" } else { "false" }) == raw => {
            *v = Value::String(raw.to_owned());
            true
        }
        Value::Array(a) => a.iter_mut().any(|x| map_scalar(x, raw)),
        Value::Object(o) => o.values_mut().any(|x| map_scalar(x, raw)),
        _ => false,
    }
}

/// Wraps the first object-valued field in a list (the error does not say which field it was).
fn wrap_first_map(v: &mut Value) -> bool {
    let Value::Object(o) = v else { return false };
    for x in o.values_mut() {
        if x.is_object() {
            *x = json!([std::mem::take(x)]);
            return true;
        }
    }
    o.values_mut().any(wrap_first_map)
}

/// Models often send numbers and booleans as strings ("396", "true"). Converts the string that the error names when it is a valid value of the expected type.
fn coerce(v: &mut Value, err: &str) -> bool {
    let Some((raw, want)) = err.strip_prefix("invalid type: string \"").and_then(|r| r.split_once("\", expected ")) else {
        return false;
    };
    let to = if want.starts_with("a boolean") {
        raw.trim().parse::<bool>().ok().map(Value::Bool)
    } else if want.starts_with(['u', 'i', 'f']) {
        serde_json::from_str::<serde_json::Number>(raw.trim()).ok().map(Value::Number)
    } else {
        None
    };
    to.is_some_and(|to| map_str(v, raw, &|_| Some(to.clone())))
}

pub type Handler = fn(&ToolCtx, Value) -> ToolResult;

pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
    pub permission: Permission,
    pub timeout: Duration,
    pub handler: Handler,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub permission: Permission,
    pub timeout_ms: u64,
}

pub const fn tool(
    name: &'static str,
    description: &'static str,
    permission: Permission,
    schema: fn() -> Value,
    handler: Handler,
) -> ToolDef {
    ToolDef { name, description, schema, permission, timeout: DEFAULT_TIMEOUT, handler }
}

pub fn registry() -> &'static [ToolDef] {
    static R: std::sync::OnceLock<Vec<ToolDef>> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        [
            fs::tools(),
            search::tools(),
            edit::tools(),
            git::tools(),
            validate::tools(),
            logs::tools(),
            memory::tools(),
            repomap::tools(),
            todos::tools(),
            web::tools(),
            browser::tools(),
            vector::tools(),
            schedule::tools(),
            system::tools(),
            ast::tools(),
        ]
        .into_iter()
        .flatten()
        .collect()
    })
}

pub fn find(name: &str) -> Option<&'static ToolDef> {
    registry().iter().find(|t| t.name == name)
}

pub fn infos() -> Vec<ToolInfo> {
    registry()
        .iter()
        .map(|t| ToolInfo {
            name: t.name,
            description: t.description,
            input_schema: (t.schema)(),
            permission: t.permission,
            timeout_ms: t.timeout.as_millis() as u64,
        })
        .collect()
}

pub fn specs(filter: impl Fn(&ToolDef) -> bool) -> Vec<ToolSpec> {
    registry()
        .iter()
        .filter(|t| filter(t))
        .map(|t| ToolSpec { name: t.name.into(), description: t.description.into(), input_schema: (t.schema)() })
        .collect()
}

/// Truncates large results so one tool call cannot flood the model context. An image result keeps
/// its data whole: `fs::take_image` moves it out into an image part before it reaches the model.
pub fn limit_output(mut v: Value) -> Value {
    if v["image"] == true {
        if let Some(data) = v.as_object_mut().and_then(|o| o.remove("base64")) {
            let mut rest = limit_output(v);
            if let Some(o) = rest.as_object_mut().filter(|o| !o.contains_key("truncated")) {
                o.insert("base64".into(), data);
            }
            return rest;
        }
    }
    let s = v.to_string();
    if s.len() <= MAX_OUTPUT_CHARS {
        return v;
    }
    let mut cut = MAX_OUTPUT_CHARS;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    json!({ "truncated": true, "originalChars": s.len(), "partial": &s[..cut], "hint": "Narrow the request (smaller range, path filter, or limit)." })
}

/// Runs a tool on a blocking thread with its timeout and the caller's cancellation token.
pub async fn call(def: &'static ToolDef, ctx: Arc<ToolCtx>, input: Value) -> ToolResult {
    let cancel = ctx.cancel.clone();
    let input = normalize_input(input);
    let task = tokio::task::spawn_blocking(move || {
        take_ignored();
        let r = (def.handler)(&ctx, input);
        // Fields the tool dropped are named in the answer, so the model learns the right names.
        let ignored = take_ignored();
        if ignored.is_empty() {
            return r;
        }
        let note = format!("{} ignored {}", def.name, ignored.join(", "));
        match r {
            Ok(Value::Object(mut o)) => {
                o.insert("ignoredInput".into(), json!(note));
                Ok(Value::Object(o))
            }
            Err(mut e) => {
                e.message = format!("{} ({note})", e.message);
                Err(e)
            }
            other => other,
        }
    });
    tokio::select! {
        _ = cancel.cancelled() => Err(ToolError::new(ToolErrorKind::Cancelled, "cancelled")),
        r = tokio::time::timeout(def.timeout, task) => match r {
            Err(_) => {
                cancel.cancel();
                Err(ToolError::new(ToolErrorKind::Timeout, format!("{} timed out after {}s", def.name, def.timeout.as_secs())))
            }
            Ok(Err(e)) => Err(ToolError::new(ToolErrorKind::Failed, format!("tool panicked: {e}"))),
            Ok(Ok(r)) => r.map(limit_output),
        },
    }
}

/// Shared JSON-schema helpers.
pub mod schema {
    use serde_json::{Value, json};

    pub fn object(props: Value, required: &[&str]) -> Value {
        json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
    }
    pub fn path(desc: &str) -> Value {
        json!({ "type": "string", "description": desc })
    }
    pub fn int(desc: &str, min: i64) -> Value {
        json!({ "type": "integer", "minimum": min, "description": desc })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::context::index::tests::temp_repo;

    pub fn ctx(files: &[(&str, &str)]) -> Arc<ToolCtx> {
        let root = temp_repo(files);
        let ws = Workspace::open(&root, &[]).unwrap();
        Arc::new(ToolCtx {
            root,
            workspace: Arc::new(RwLock::new(Some(ws))),
            cancel: CancellationToken::new(),
            seen: Arc::default(),
            edits: Arc::default(),
            task_id: None,
            allow_outside_edit: false,
        })
    }

    pub fn run(c: &ToolCtx, name: &str, input: Value) -> ToolResult {
        (find(name).unwrap_or_else(|| panic!("no tool {name}")).handler)(c, normalize_input(input))
    }

    #[derive(Deserialize, Debug)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Probe {
        query: String,
        #[serde(default)]
        case_sensitive: bool,
        #[serde(default)]
        glob: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        label: Option<String>,
    }

    #[test]
    fn inputs_in_other_shapes_are_repaired() {
        take_ignored();
        let p: Probe = parse(json!({ "pattern": "x", "path": "design/SKILL.md", "case": "true", "max_results": "5" })).unwrap();
        assert_eq!((p.query.as_str(), p.case_sensitive, p.glob.as_deref(), p.limit), ("x", true, Some("design/SKILL.md"), Some(5)));
        let p: Probe = parse(json!({ "query": "x", "path": "src" })).unwrap();
        assert_eq!(p.glob.as_deref(), Some("src/**"), "a folder covers what is under it");
        let p: Probe = parse(json!(r#"{"search": "a \"b\"", "tags": "one.rs", "stepNumber": 3, "limit": null}"#)).unwrap();
        assert_eq!((p.query.as_str(), p.tags.as_slice(), p.limit), ("a \"b\"", ["one.rs".to_string()].as_slice(), None));
        assert_eq!(take_ignored(), ["`stepNumber` (not an input of this tool)"], "a field nothing reads is dropped and reported");
        let p: Probe = parse(json!({ "arguments": { "query": "x", "tags": "[\"a\", \"b\"]", "label": 7 } })).unwrap();
        assert_eq!((p.tags.len(), p.label.as_deref()), (2, Some("7")));
        let p: Probe = parse(json!("needle")).unwrap();
        assert_eq!(p.query, "needle", "a bare value is the required field");
        assert!(parse::<Probe>(json!({ "limit": 3 })).unwrap_err().message.contains("missing field `query`"));
    }

    #[test]
    fn a_field_under_two_names_keeps_its_own_name() {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Find {
            #[serde(alias = "pattern")]
            glob: String,
            #[serde(default)]
            limit: Option<usize>,
        }
        take_ignored();
        let f: Find = parse(json!({ "pattern": "**/*.ts", "glob": "src/**", "max_depth": 3, "limit": 5 })).unwrap();
        assert_eq!((f.glob.as_str(), f.limit), ("src/**", Some(5)), "the field's own name wins");
        let ignored = take_ignored();
        assert_eq!(ignored.len(), 2, "{ignored:?}");
        assert!(
            ignored.iter().any(|n| n.starts_with("`max_depth`"))
                && ignored.iter().any(|n| n.starts_with("`pattern` (another name for `glob`")),
            "{ignored:?}"
        );
        // In a nested list item too.
        #[derive(Deserialize)]
        struct Batch {
            items: Vec<Find>,
        }
        let b: Batch = parse(json!({ "items": [{ "glob": "a" }, { "glob": "b", "pattern": "c" }] })).unwrap();
        assert_eq!(b.items[1].glob, "b");
        take_ignored();
    }

    #[test]
    fn error_kinds_map_to_one_class() {
        use ErrorClass as C;
        use ToolErrorKind as K;
        assert_eq!(K::Transient.class(), C::Retryable);
        assert_eq!(K::Timeout.class(), C::Retryable);
        assert_eq!(K::Forbidden.class(), C::PolicyViolation);
        assert_eq!(K::InvalidInput.class(), C::UserError);
        assert_eq!(K::Stale.class(), C::UserError);
        assert_eq!(K::Io.class(), C::Fatal);
        assert_eq!(K::Cancelled.class(), C::Fatal);
        let transient = ToolError::io(std::io::Error::from(std::io::ErrorKind::Interrupted), "read");
        assert_eq!(transient.kind, K::Transient);
        assert_eq!(ToolError::io(std::io::Error::from(std::io::ErrorKind::PermissionDenied), "read").kind, K::Io);
        assert_eq!(ToolError::io(std::io::Error::from(std::io::ErrorKind::NotFound), "read").kind, K::NotFound);
    }

    #[test]
    fn retry_backoff_doubles_and_stays_bounded() {
        assert_eq!(retry_backoff(1, 0), Duration::from_millis(200));
        assert_eq!(retry_backoff(2, 0), Duration::from_millis(400));
        assert_eq!(retry_backoff(3, 99), Duration::from_millis(899));
        assert_eq!(retry_backoff(3, 100), Duration::from_millis(800), "jitter wraps below 100 ms");
        assert_eq!(retry_backoff(40, 0), Duration::from_millis(200 << 6), "the doubling is capped");
        assert_eq!(retry_backoff(0, 0), Duration::from_millis(200));
    }

    #[test]
    fn risk_follows_permission() {
        assert_eq!(ToolRisk::from(Permission::Read), ToolRisk::ReadOnly);
        assert_eq!(ToolRisk::from(Permission::Execute), ToolRisk::Mutating);
        assert_eq!(ToolRisk::from(Permission::Delete), ToolRisk::Destructive);
    }

    #[test]
    fn registry_names_are_unique_and_schemas_are_objects() {
        let mut names: Vec<_> = registry().iter().map(|t| t.name).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n);
        for t in registry() {
            assert_eq!((t.schema)()["type"], "object", "{}", t.name);
        }
        for required in [
            "list_files",
            "find_files",
            "get_file_tree",
            "get_file_metadata",
            "detect_language",
            "get_project_structure",
            "search_text",
            "search_regex",
            "find_all",
            "find_symbol",
            "find_references",
            "find_definition",
            "search_files_by_content",
            "read_file",
            "read_range",
            "read_multiple_files",
            "read_symbol",
            "get_file_outline",
            "replace_text",
            "replace_all",
            "insert_at_line",
            "delete_range",
            "apply_patch",
            "create_file",
            "rename_file",
            "delete_file",
            "git_status",
            "git_diff",
            "git_log",
            "git_show",
            "get_changed_files",
            "get_file_history",
            "format_code",
            "run_linter",
            "run_tests",
            "check_build",
            "get_diagnostics",
            "run_command",
            "render_svg",
        ] {
            assert!(find(required).is_some(), "missing tool {required}");
        }
    }

    #[test]
    fn resolve_blocks_traversal_secrets_git_and_symlink_escapes() {
        let c = ctx(&[("a.txt", "x"), (".env", "S=1")]);
        assert_eq!(c.resolve("./a.txt").unwrap().1, "a.txt");
        assert_eq!(c.resolve(&c.root.join("a.txt").to_string_lossy()).unwrap().1, "a.txt");
        assert_eq!(c.resolve(".env").unwrap().1, ".env");
        for bad in ["../x", "/etc/passwd", ".git/config", ".GIT/config", "a/../../x", ""] {
            assert!(c.resolve(bad).is_err(), "{bad} should be rejected");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", c.root.join("link")).unwrap();
            assert_eq!(c.resolve("link/x").unwrap_err().kind, ToolErrorKind::Forbidden);
            std::os::unix::fs::symlink("/tmp/cortex-missing-outside-target", c.root.join("dangling")).unwrap();
            assert_eq!(c.resolve("dangling").unwrap_err().kind, ToolErrorKind::Forbidden);
        }
    }

    #[cfg(unix)]
    #[test]
    fn outside_edit_writes_a_file_the_user_owns() {
        let c = ctx(&[("a.txt", "in\n")]);
        let dir = std::env::temp_dir().join(format!("cortex-outside-edit-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let file = dir.join("note.txt");
        std::fs::write(&file, "outside\n").unwrap();
        std::fs::write(dir.join(".git/config"), "x\n").unwrap();
        let path = file.to_string_lossy().to_string();
        assert_eq!(
            run(&c, "replace_text", json!({ "path": path, "oldText": "outside", "newText": "changed" })).unwrap_err().kind,
            ToolErrorKind::Forbidden
        );
        let mut open = ToolCtx {
            root: c.root.clone(),
            workspace: c.workspace.clone(),
            cancel: c.cancel.clone(),
            seen: c.seen.clone(),
            edits: c.edits.clone(),
            task_id: None,
            allow_outside_edit: true,
        };
        run(&open, "replace_text", json!({ "path": path, "oldText": "outside", "newText": "changed" })).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "changed\n");
        let created = dir.join("new.txt");
        run(&open, "create_file", json!({ "path": created.to_string_lossy(), "content": "new\n" })).unwrap();
        assert_eq!(std::fs::read_to_string(&created).unwrap(), "new\n");
        assert_eq!(
            run(&open, "replace_text", json!({ "path": dir.join(".git/config").to_string_lossy(), "oldText": "x", "newText": "y" }))
                .unwrap_err()
                .kind,
            ToolErrorKind::Forbidden
        );
        assert_eq!(
            run(&open, "create_file", json!({ "path": "/etc/cortex-outside", "content": "no" })).unwrap_err().kind,
            ToolErrorKind::Forbidden
        );
        let link = dir.join("etc-link");
        std::os::unix::fs::symlink("/etc", &link).unwrap();
        assert_eq!(
            run(&open, "create_file", json!({ "path": link.join("cortex-outside").to_string_lossy(), "content": "no" })).unwrap_err().kind,
            ToolErrorKind::Forbidden
        );
        let real = dir.join("real");
        std::fs::create_dir(&real).unwrap();
        let alias = dir.join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        run(&open, "create_file", json!({ "path": alias.join("via.txt").to_string_lossy(), "content": "via\n" })).unwrap();
        assert_eq!(std::fs::read_to_string(real.join("via.txt")).unwrap(), "via\n");
        let op = open.edits.lock().unwrap().operations[0].id;
        open.allow_outside_edit = false;
        undo(&open, op).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "outside\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn secret_named_files_are_readable_writable_and_searchable() {
        let c = ctx(&[("a.txt", "x"), (".env", "KEY=old\n")]);
        assert!(run(&c, "read_file", json!({ "path": ".env" })).unwrap()["content"].as_str().unwrap().contains("KEY=old"));
        run(&c, "create_file", json!({ "path": ".env.local", "content": "TOKEN=abc\n" })).unwrap();
        assert_eq!(std::fs::read_to_string(c.root.join(".env.local")).unwrap(), "TOKEN=abc\n");
        let r = run(&c, "replace_text", json!({ "path": ".env", "oldText": "KEY=old", "newText": "KEY=new" })).unwrap();
        assert_eq!(std::fs::read_to_string(c.root.join(".env")).unwrap(), "KEY=new\n");
        assert!(!r.to_string().contains("KEY="), "secret values stay out of diffs");
        assert!(run(&c, "create_file", json!({ "path": ".git/x", "content": "" })).is_err());
    }

    #[test]
    fn bare_names_resolve_to_one_indexed_file() {
        let c = ctx(&[("src/ui/Grid.vue", "<a/>\n"), ("a/x.ts", "1"), ("b/x.ts", "2")]);
        assert_eq!(c.resolve_existing("Grid.vue").unwrap().1, "src/ui/Grid.vue");
        assert_eq!(c.resolve_existing("ui/Grid.vue").unwrap().1, "src/ui/Grid.vue");
        assert_eq!(c.resolve_existing("x.ts").unwrap_err().kind, ToolErrorKind::Ambiguous);
        assert_eq!(c.resolve_existing("Nope.vue").unwrap().1, "Nope.vue");
        run(&c, "edit_files", json!({ "edits": [{ "path": "Grid.vue", "oldText": "a", "newText": "b" }] })).unwrap();
        assert_eq!(std::fs::read_to_string(c.root.join("src/ui/Grid.vue")).unwrap(), "<b/>\n");
    }

    #[test]
    fn undo_restores_only_untouched_files() {
        let c = ctx(&[("a.txt", "a\n"), ("b.txt", "b\n")]);
        let patch = "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+A\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-b\n+B\n";
        run(&c, "apply_patch", json!({ "patch": patch })).unwrap();
        std::fs::write(c.root.join("b.txt"), "B\nuser line\n").unwrap();
        let r = undo(&c, 0).unwrap();
        assert_eq!(r["restored"], json!(["a.txt"]));
        assert_eq!(r["conflicts"][0]["path"], "b.txt");
        assert_eq!(std::fs::read_to_string(c.root.join("a.txt")).unwrap(), "a\n");
        assert_eq!(std::fs::read_to_string(c.root.join("b.txt")).unwrap(), "B\nuser line\n");
        run(&c, "create_file", json!({ "path": "n.txt", "content": "x" })).unwrap();
        let id = c.edits.lock().unwrap().operations.iter().rposition(|o| o.tool == "create_file").unwrap();
        undo(&c, id).unwrap();
        assert!(!c.root.join("n.txt").exists());
        assert!(pending(&c.edits.lock().unwrap()).iter().all(|p| p.path != "n.txt"), "an undo leaves nothing to review");
        assert!(undo(&c, id).is_err());
    }

    #[test]
    fn pending_aggregates_and_keep_revert_settle_files() {
        let c = ctx(&[("a.txt", "1\n2\n"), ("b.txt", "x\n")]);
        run(&c, "replace_text", json!({ "path": "a.txt", "oldText": "1\n", "newText": "one\n" })).unwrap();
        run(&c, "insert_at_line", json!({ "path": "a.txt", "line": 3, "text": "3" })).unwrap();
        run(&c, "replace_text", json!({ "path": "b.txt", "oldText": "x", "newText": "y" })).unwrap();
        let p = pending(&c.edits.lock().unwrap());
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].path.as_str(), p[0].added, p[0].removed, p[0].original.as_deref()), ("a.txt", 2, 1, Some("1\n2\n")));
        assert_eq!(keep(&c, Some(&["b.txt".into()]), None), ["b.txt"]);
        let r = revert(&c, None, None).unwrap();
        assert_eq!(r["reverted"], json!(["a.txt"]));
        assert_eq!(std::fs::read_to_string(c.root.join("a.txt")).unwrap(), "1\n2\n");
        assert_eq!(std::fs::read_to_string(c.root.join("b.txt")).unwrap(), "y\n");
        assert!(pending(&c.edits.lock().unwrap()).is_empty());
        run(&c, "replace_text", json!({ "path": "b.txt", "oldText": "y", "newText": "z" })).unwrap();
        std::fs::write(c.root.join("b.txt"), "user\n").unwrap();
        assert_eq!(revert(&c, None, None).unwrap()["conflicts"][0]["path"], "b.txt");
        assert_eq!(std::fs::read_to_string(c.root.join("b.txt")).unwrap(), "user\n");
    }

    /// Each chat tab reviews only its own task's changes (and its subagents'): keeping or reverting
    /// them leaves another task's changes pending.
    #[test]
    fn pending_keep_and_revert_can_be_limited_to_one_task() {
        let c = ctx(&[("a.txt", "a\n"), ("b.txt", "b\n"), ("s.txt", "s\n")]);
        let as_task = |id: &str| ToolCtx {
            root: c.root.clone(),
            workspace: c.workspace.clone(),
            cancel: c.cancel.clone(),
            seen: c.seen.clone(),
            edits: c.edits.clone(),
            task_id: Some(id.into()),
            allow_outside_edit: false,
        };
        let (one, sub, two, other) = (as_task("c1"), as_task("c1-sub1"), as_task("c2"), as_task("c1x"));
        run(&one, "replace_text", json!({ "path": "a.txt", "oldText": "a", "newText": "A" })).unwrap();
        run(&sub, "replace_text", json!({ "path": "s.txt", "oldText": "s", "newText": "S" })).unwrap();
        run(&two, "replace_text", json!({ "path": "b.txt", "oldText": "b", "newText": "B" })).unwrap();
        run(&other, "create_file", json!({ "path": "x.txt", "content": "x" })).unwrap();
        let paths = |task: Option<&str>| pending_for(&c.edits.lock().unwrap(), task).into_iter().map(|p| p.path).collect::<Vec<_>>();
        assert_eq!(paths(Some("c1")), ["a.txt", "s.txt"], "the task and its subagent, not a task whose id only starts the same");
        assert_eq!(paths(Some("c2")), ["b.txt"]);
        assert_eq!(paths(None).len(), 4);
        assert_eq!(revert(&c, None, Some("c1")).unwrap()["reverted"], json!(["a.txt", "s.txt"]));
        assert_eq!(std::fs::read_to_string(c.root.join("b.txt")).unwrap(), "B\n", "the other tab's change stays");
        assert_eq!(keep(&c, None, Some("c2")), ["b.txt"]);
        assert_eq!(paths(None), ["x.txt"]);
    }

    #[test]
    fn checkpoints_survive_a_reload_and_undo_still_works() {
        let c = ctx(&[("a.txt", "a\n")]);
        let file = c.root.join(".anvil-data").join("checkpoints.json");
        *c.edits.lock().unwrap() = EditLog::open(file.clone());
        run(&c, "replace_text", json!({ "path": "a.txt", "oldText": "a", "newText": "b" })).unwrap();
        let reloaded = EditLog::open(file);
        assert_eq!(reloaded.operations.len(), 1);
        assert_eq!(pending(&reloaded).len(), 1);
        *c.edits.lock().unwrap() = reloaded;
        undo(&c, 0).unwrap();
        assert_eq!(std::fs::read_to_string(c.root.join("a.txt")).unwrap(), "a\n");
    }

    #[test]
    fn limits_large_output() {
        let big = "A".repeat(MAX_OUTPUT_CHARS * 3);
        let img = limit_output(json!({ "image": true, "mediaType": "image/png", "base64": big }));
        assert_eq!(img["base64"].as_str().map(str::len), Some(MAX_OUTPUT_CHARS * 3), "image data is not cut");
        let v = limit_output(json!({ "s": "x".repeat(MAX_OUTPUT_CHARS * 2) }));
        assert_eq!(v["truncated"], true);
    }
}
