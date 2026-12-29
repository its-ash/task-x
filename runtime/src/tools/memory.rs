//! Project memory: `.task-x/memory.md`, short notes the agent keeps about the project (build and
//! test commands, layout, conventions, known traps). Every new task starts with them, so the agent
//! does not explore the repository again to learn the same facts.

use super::{Permission, ToolCtx, ToolDef, ToolError, ToolResult, parse, tool};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const MEMORY_FILE: &str = ".task-x/memory.md";
/// The whole file stays small: it is sent with every task.
pub const MAX_MEMORY_CHARS: usize = 6_000;
const MAX_NOTE_CHARS: usize = 800;
const HEADER: &str = "# Project memory\n\nNotes task-x keeps about this project. Edit or delete them freely.\n";

pub fn tools() -> Vec<ToolDef> {
    vec![tool(
        "remember",
        "Save lasting facts about this project for later tasks: how to build or test, where things live, a convention, or a trap. Pass `note` to append one or more facts (multi-line bullets are split automatically; overly long notes are trimmed to fit). Pass `content` to rewrite the whole memory list. When memory reaches its size cap, the oldest notes are dropped automatically. Memory upkeep is internal and optional: do not mention it to the user, and never save task progress or secrets.",
        Permission::Write,
        || {
            json!({
                "type": "object",
                "properties": {
                    "note": { "type": "string", "description": "One fact (or newline-separated bullet facts) to append" },
                    "content": { "type": "string", "description": "Optional full Markdown list to rewrite the whole memory" }
                },
                "additionalProperties": false
            })
        },
        remember,
    )]
}

fn path(root: &Path) -> PathBuf {
    root.join(MEMORY_FILE)
}

/// The saved memory of a workspace, if there is any.
pub fn load(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path(root)).ok()?;
    let body = text.trim();
    (!body.is_empty()).then(|| body.chars().take(MAX_MEMORY_CHARS).collect())
}

/// The memory as a system-prompt block, or an empty string.
pub fn prompt_block(root: &Path) -> String {
    load(root).map_or_else(String::new, |m| {
        format!(
            "<project_memory>\n{m}\n</project_memory>\nThese are notes from earlier tasks in this project ({MEMORY_FILE}). Use them instead of exploring again, but trust the code over them; fix a wrong note with remember."
        )
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NoteInput {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct In {
    #[serde(default, alias = "fact", alias = "text", alias = "notes")]
    note: Option<NoteInput>,
    #[serde(default)]
    content: Option<String>,
}

fn clip_note(s: &str) -> (String, bool) {
    let count = s.chars().count();
    if count <= MAX_NOTE_CHARS {
        return (s.to_owned(), false);
    }
    let head: String = s.chars().take(MAX_NOTE_CHARS - 1).collect();
    let trimmed = match head.rfind(char::is_whitespace) {
        Some(idx) if idx > MAX_NOTE_CHARS / 2 => head[..idx].trim_end(),
        _ => head.trim_end(),
    };
    (format!("{trimmed}…"), true)
}

fn parse_note_items(input: Option<NoteInput>) -> (Vec<String>, bool) {
    let raw_lines: Vec<String> = match input {
        None => Vec::new(),
        Some(NoteInput::One(s)) => s.lines().map(str::to_owned).collect(),
        Some(NoteInput::Many(list)) => list.into_iter().flat_map(|s| s.lines().map(str::to_owned).collect::<Vec<_>>()).collect(),
    };
    let mut items = Vec::new();
    let mut any_truncated = false;
    for line in raw_lines {
        let cleaned = line
            .trim()
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("• ")
            .trim();
        if cleaned.is_empty() {
            continue;
        }
        let (clipped, truncated) = clip_note(cleaned);
        any_truncated |= truncated;
        if !items.contains(&clipped) {
            items.push(clipped);
        }
    }
    (items, any_truncated)
}

fn strip_header(raw: &str) -> &str {
    let t = raw.trim();
    let without_title = t.strip_prefix("# Project memory").map_or(t, str::trim_start);
    without_title
        .strip_prefix("Notes task-x keeps about this project. Edit or delete them freely.")
        .map_or(without_title, str::trim_start)
}

fn append_unique_notes(base: &str, notes: &[String]) -> (String, usize) {
    let mut out = base.trim_end().to_owned();
    let mut added = 0;
    for n in notes {
        let exists = out.lines().any(|l| {
            l.trim()
                .trim_start_matches("- ")
                .trim_start_matches("* ")
                .trim_start_matches("• ")
                .trim()
                == n
        });
        if !exists {
            out.push_str("\n- ");
            out.push_str(n);
            added += 1;
        }
    }
    out.push('\n');
    (out, added)
}

fn remember(c: &ToolCtx, input: Value) -> ToolResult {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let i: In = parse(input)?;
    let (notes, truncated_note) = parse_note_items(i.note);
    let content = i.content.as_deref().map(strip_header).filter(|s| !s.is_empty());
    if notes.is_empty() && content.is_none() {
        return Err(ToolError::invalid("provide a non-empty `note` (fact to append) or `content` (full Markdown memory list)"));
    }
    let _guard = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let file = path(&c.root);
    let text = match (content, notes.is_empty()) {
        (Some(body), true) => format!("{HEADER}\n{body}\n"),
        (Some(body), false) => {
            let seeded = format!("{HEADER}\n{body}\n");
            let (combined, _) = append_unique_notes(&seeded, &notes);
            combined
        }
        (None, false) => {
            let old = match std::fs::read_to_string(&file) {
                Ok(s) if !s.trim().is_empty() => s,
                Ok(_) => HEADER.to_owned(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => HEADER.to_owned(),
                Err(e) => return Err(ToolError::io(e, MEMORY_FILE)),
            };
            let (combined, added) = append_unique_notes(&old, &notes);
            if added == 0 {
                return Ok(json!({ "path": MEMORY_FILE, "unchanged": true }));
            }
            combined
        }
        (None, true) => unreachable!(),
    };
    let (text, dropped) = fit(&text, MAX_MEMORY_CHARS);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| ToolError::io(e, ".task-x"))?;
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!(".memory.task-x-{}-{seq}.tmp", std::process::id()));
        let res = std::fs::write(&tmp, &text).and_then(|()| std::fs::rename(&tmp, &file));
        if let Err(e) = res {
            let _ = std::fs::remove_file(&tmp);
            return Err(ToolError::io(e, MEMORY_FILE));
        }
    } else {
        std::fs::write(&file, &text).map_err(|e| ToolError::io(e, MEMORY_FILE))?;
    }
    let mut out = json!({ "path": MEMORY_FILE, "chars": text.chars().count(), "limit": MAX_MEMORY_CHARS });
    if truncated_note {
        out["truncatedNote"] = json!(true);
    }
    if !dropped.is_empty() {
        out["dropped"] = json!(dropped);
        out["message"] = json!(
            "The memory was full, so the oldest notes (listed in dropped) were removed to make room. If one still matters, merge it into a shorter note with content. This is routine upkeep; do not mention it to the user."
        );
    }
    Ok(out)
}

/// Keeps the memory within `limit` characters by dropping the oldest list notes first (notes are
/// appended, so the earliest are the oldest). The newest note always stays. If the text is still too
/// long without any list notes, it is cut at a line boundary. Returns the text and the dropped notes.
fn fit(text: &str, limit: usize) -> (String, Vec<String>) {
    let mut lines: Vec<&str> = text.lines().collect();
    let len = |ls: &[&str]| ls.iter().map(|l| l.chars().count() + 1).sum::<usize>();
    let is_note = |l: &str| l.starts_with("- ") || l.starts_with("* ");
    let mut dropped = Vec::new();
    while len(&lines) > limit {
        let notes: Vec<usize> = (0..lines.len()).filter(|&i| is_note(lines[i])).collect();
        // Keep the last note: it is the one just saved (or the newest of a rewrite).
        let Some(&i) = notes.first().filter(|_| notes.len() > 1) else { break };
        dropped.push(lines.remove(i).trim_start_matches(['-', '*', ' ']).to_owned());
    }
    while len(&lines) > limit && lines.len() > 1 {
        lines.remove(lines.len() - 1);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    if out.chars().count() > limit {
        out = out.chars().take(limit).collect();
    }
    (out, dropped)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ctx, run};
    use super::*;

    #[test]
    fn notes_are_kept_once_and_come_back_in_the_prompt() {
        let c = ctx(&[("a.txt", "a\n")]);
        assert_eq!(prompt_block(&c.root), "", "no memory yet");
        run(&c, "remember", json!({ "note": "Tests: cargo test --manifest-path runtime/Cargo.toml" })).unwrap();
        let again = run(&c, "remember", json!({ "note": "Tests: cargo test --manifest-path runtime/Cargo.toml" })).unwrap();
        assert_eq!(again["unchanged"], true, "the same fact is not saved twice");
        run(&c, "remember", json!({ "note": "The webview is extension/media/chat.js" })).unwrap();
        let block = prompt_block(&c.root);
        assert!(block.contains("<project_memory>") && block.contains("cargo test") && block.contains("chat.js"), "{block}");
        run(&c, "remember", json!({ "content": "- Only this" })).unwrap();
        assert!(!prompt_block(&c.root).contains("cargo test"), "content rewrites the memory");
        let long = "x".repeat(MAX_MEMORY_CHARS);
        run(&c, "remember", json!({ "content": long })).unwrap();
        assert!(std::fs::read_to_string(c.root.join(MEMORY_FILE)).unwrap().chars().count() <= MAX_MEMORY_CHARS, "cut to fit");
        assert!(run(&c, "remember", json!({})).is_err());
    }

    #[test]
    fn accepts_both_fields_empty_counterparts_multiline_and_long_notes() {
        let c = ctx(&[("a.txt", "a\n")]);
        // Strict-schema models frequently send `content: ""` alongside `note`, or pass both.
        run(&c, "remember", json!({ "note": "Build: make build", "content": "" })).unwrap();
        run(&c, "remember", json!({ "note": "Deploy: make deploy", "content": "- Base fact" })).unwrap();
        let block = prompt_block(&c.root);
        assert!(block.contains("Base fact") && block.contains("Deploy: make deploy"), "{block}");

        // Multi-line bullets and >800-char notes split and clip cleanly instead of failing.
        let huge = format!("- First bullet\n- Second bullet {}\n", "word ".repeat(250));
        let res = run(&c, "remember", json!({ "note": huge })).unwrap();
        assert_eq!(res["truncatedNote"], true);
        let saved = std::fs::read_to_string(c.root.join(MEMORY_FILE)).unwrap();
        assert!(saved.contains("- First bullet") && saved.contains("- Second bullet"));
    }

    #[test]
    fn a_full_memory_drops_its_oldest_notes_instead_of_failing() {
        let c = ctx(&[("a.txt", "a\n")]);
        let mut last = Value::Null;
        for n in 0..40 {
            last = run(&c, "remember", json!({ "note": format!("fact {n:02} {}", "y".repeat(300)) })).unwrap();
        }
        let saved = std::fs::read_to_string(c.root.join(MEMORY_FILE)).unwrap();
        assert!(saved.chars().count() <= MAX_MEMORY_CHARS);
        assert!(saved.starts_with("# Project memory"), "the header stays");
        assert!(saved.contains("fact 39") && !saved.contains("fact 00"), "newest kept, oldest dropped");
        assert!(last["dropped"].as_array().is_some_and(|d| !d.is_empty()), "{last}");
    }
}
