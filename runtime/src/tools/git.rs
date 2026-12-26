//! Read-only git tools. Mutating git operations are not exposed.

use super::exec;
use super::schema::{int, object, path};
use super::{Permission, ToolCtx, ToolDef, ToolError, ToolErrorKind, ToolResult, parse, tool};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LOG: usize = 100;
const LOG_FORMAT: &str = "--format=%H%x1f%an%x1f%aI%x1f%s";

pub fn tools() -> Vec<ToolDef> {
    use Permission::Read;
    vec![
        tool("git_status", "Current branch and changed files (git status).", Read, || object(json!({}), &[]), git_status),
        tool(
            "git_diff",
            "Show the diff of the working tree (or staged changes, or against a revision).",
            Read,
            || {
                object(
                    json!({ "staged": { "type": "boolean" }, "rev": { "type": "string", "description": "Compare against this revision" }, "path": path("Limit to this path") }),
                    &[],
                )
            },
            git_diff,
        ),
        tool(
            "git_log",
            "Recent commits (hash, author, date, subject).",
            Read,
            || object(json!({ "limit": int("Max commits (default 20, max 100)", 1), "path": path("Limit to this path") }), &[]),
            git_log,
        ),
        tool(
            "git_show",
            "Show one commit with its stat and patch.",
            Read,
            || object(json!({ "rev": { "type": "string" } }), &["rev"]),
            git_show,
        ),
        tool(
            "get_changed_files",
            "Paths changed relative to HEAD, including untracked files.",
            Read,
            || object(json!({}), &[]),
            get_changed_files,
        ),
        tool(
            "get_file_history",
            "Commits that changed a file (follows renames).",
            Read,
            || object(json!({ "path": path("File path"), "limit": int("Max commits (default 20, max 100)", 1) }), &["path"]),
            get_file_history,
        ),
        tool(
            "git_blame",
            "Show commit hash, author, date, and line text for a line range of a file (git blame).",
            Read,
            || {
                object(
                    json!({
                        "path": path("File path"),
                        "start": int("1-based start line (default 1)", 1),
                        "end": int("1-based end line (default start+80, max 200 lines)", 1)
                    }),
                    &["path"],
                )
            },
            git_blame,
        ),
        tool(
            "git_branch",
            "List local branches (and optionally tags) with the current branch highlighted.",
            Read,
            || object(json!({ "includeTags": { "type": "boolean", "description": "Also include recent tags" } }), &[]),
            git_branch,
        ),
    ]
}

/// Settings that keep git from running a program the repository names. Git runs outside the
/// sandbox, and a sandboxed command can write `.git/config`, so `core.fsmonitor` (run on every
/// status) and hooks are turned off; diff and show also pass `--no-ext-diff --no-textconv`.
pub const SAFE_GIT: &[&str] = &["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", "-c", "core.untrackedCache=false"];

fn git(c: &ToolCtx, args: &[&str]) -> Result<String, ToolError> {
    let mut argv: Vec<String> =
        ["git", "--no-pager", "-c", "core.quotepath=off", "-c", "color.ui=false"].iter().chain(SAFE_GIT).map(|s| s.to_string()).collect();
    argv.extend(args.iter().map(|s| s.to_string()));
    // A broken user git config (for example `gpg.format=ssh` on git 2.33) makes `git log` and
    // `git show` fail even though status still works. These tools read the repository, not the
    // user's signing setup.
    let o = exec::run_with_env(
        &argv,
        &c.root,
        ".",
        GIT_TIMEOUT,
        &c.cancel,
        &[("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", "/dev/null")],
    )?;
    if o.timed_out {
        return Err(ToolError::new(ToolErrorKind::Timeout, "git timed out"));
    }
    if !o.success {
        return Err(ToolError::new(ToolErrorKind::Failed, format!("git {}: {}", args.first().unwrap_or(&""), o.stderr.trim())));
    }
    Ok(o.stdout)
}

/// Revisions may be hashes, refs, or relative refs (`HEAD~2`); never options.
pub fn valid_rev(rev: &str) -> Result<&str, ToolError> {
    let ok = !rev.is_empty()
        && rev.len() <= 200
        && !rev.starts_with('-')
        && !rev.contains("..")
        && rev.chars().all(|c| c.is_ascii_alphanumeric() || "._/~^@{}-".contains(c));
    if ok { Ok(rev) } else { Err(ToolError::invalid(format!("invalid revision '{rev}'"))) }
}

fn parse_log(out: &str) -> Vec<Value> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('\x1f').collect();
            (p.len() == 4).then(|| json!({ "hash": p[0], "author": p[1], "date": p[2], "subject": p[3] }))
        })
        .collect()
}

fn git_status(c: &ToolCtx, _: Value) -> ToolResult {
    let out = git(c, &["status", "--porcelain=v1", "-b", "-uall"])?;
    let mut branch = None;
    let mut files = Vec::new();
    for l in out.lines() {
        if let Some(b) = l.strip_prefix("## ") {
            branch = Some(b.to_owned());
        } else if l.len() > 3 {
            files.push(json!({ "status": l[..2].trim(), "path": &l[3..] }));
        }
    }
    Ok(json!({ "branch": branch, "files": files, "clean": files.is_empty() }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiffIn {
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    rev: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

fn git_diff(c: &ToolCtx, input: Value) -> ToolResult {
    let i: DiffIn = parse(input)?;
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv"];
    if i.staged {
        args.push("--cached");
    }
    if let Some(r) = &i.rev {
        args.push(valid_rev(r)?);
    }
    let rel = i.path.as_deref().map(|p| c.resolve(p).map(|r| r.1)).transpose()?;
    args.push("--");
    if let Some(r) = &rel {
        args.push(r);
    }
    let diff = git(c, &args)?;
    Ok(json!({ "diff": diff, "empty": diff.is_empty() }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogIn {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    path: Option<String>,
}

fn log(c: &ToolCtx, limit: Option<usize>, path: Option<&str>, follow: bool) -> ToolResult {
    let n = format!("-n{}", limit.unwrap_or(20).clamp(1, MAX_LOG));
    let rel = path.map(|p| c.resolve(p).map(|r| r.1)).transpose()?;
    let mut args = vec!["log", n.as_str(), LOG_FORMAT];
    if follow {
        args.push("--follow");
    }
    args.push("--");
    if let Some(r) = &rel {
        args.push(r);
    }
    Ok(json!({ "commits": parse_log(&git(c, &args)?) }))
}

fn git_log(c: &ToolCtx, input: Value) -> ToolResult {
    let i: LogIn = parse(input)?;
    log(c, i.limit, i.path.as_deref(), false)
}

fn get_file_history(c: &ToolCtx, input: Value) -> ToolResult {
    let i: LogIn = parse(input)?;
    let p = i.path.ok_or_else(|| ToolError::invalid("path is required"))?;
    log(c, i.limit, Some(&p), true)
}

fn git_show(c: &ToolCtx, input: Value) -> ToolResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct In {
        rev: String,
    }
    let i: In = parse(input)?;
    let out = git(c, &["show", "--stat", "--patch", "--no-ext-diff", "--no-textconv", valid_rev(&i.rev)?, "--"])?;
    Ok(json!({ "rev": i.rev, "show": out }))
}

fn get_changed_files(c: &ToolCtx, _: Value) -> ToolResult {
    let out = git(c, &["status", "--porcelain=v1", "-uall"])?;
    let files: Vec<Value> = out.lines().filter(|l| l.len() > 3).map(|l| json!({ "status": l[..2].trim(), "path": &l[3..] })).collect();
    Ok(json!({ "files": files }))
}

#[derive(Deserialize)]
struct BlameIn {
    path: String,
    start: Option<usize>,
    end: Option<usize>,
}

fn git_blame(c: &ToolCtx, input: Value) -> ToolResult {
    let i: BlameIn = parse(input)?;
    let (_, rel) = c.resolve_existing(&i.path)?;
    let start = i.start.unwrap_or(1).max(1);
    let end = i.end.unwrap_or(start + 80).clamp(start, start + 200);
    let range = format!("{start},{end}");
    let out = git(c, &["blame", "-L", &range, "--date=short", "--", &rel])?;
    Ok(json!({ "path": rel, "start": start, "end": end, "blame": out }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchIn {
    #[serde(default)]
    include_tags: bool,
}

fn git_branch(c: &ToolCtx, input: Value) -> ToolResult {
    let i: BranchIn = parse(input)?;
    let out = git(c, &["branch", "--format=%(HEAD)%09%(refname:short)%09%(objectname:short)"])?;
    let mut current = String::new();
    let mut branches = Vec::new();
    for line in out.lines() {
        let mut cols = line.split('\t');
        let head = cols.next().unwrap_or("").trim();
        let name = cols.next().unwrap_or("").trim();
        let sha = cols.next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        if head == "*" {
            current = name.to_owned();
        }
        branches.push(json!({ "name": name, "commit": sha, "current": head == "*" }));
    }
    let mut res = json!({ "current": current, "branches": branches });
    if i.include_tags {
        let tags: Vec<String> = git(c, &["tag", "--sort=-creatordate"]).unwrap_or_default().lines().take(50).map(str::to_owned).collect();
        res["tags"] = json!(tags);
    }
    Ok(res)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::tests::{ctx, run};
    use super::*;

    #[test]
    fn reads_status_diff_log_and_rejects_option_injection() {
        let c = ctx(&[("a.txt", "one\n")]);
        let g = |a: &[&str]| {
            let o = std::process::Command::new("git")
                .args(a)
                .current_dir(&c.root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .unwrap();
            assert!(o.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "add", "."]);
        g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "first"]);
        std::fs::write(c.root.join("a.txt"), "two\n").unwrap();
        let s = run(&c, "git_status", json!({})).unwrap();
        assert_eq!(s["files"], json!([{ "status": "M", "path": "a.txt" }]));
        assert!(run(&c, "git_diff", json!({})).unwrap()["diff"].as_str().unwrap().contains("+two"));
        assert_eq!(run(&c, "git_log", json!({})).unwrap()["commits"][0]["subject"], "first");
        assert_eq!(run(&c, "get_file_history", json!({ "path": "a.txt" })).unwrap()["commits"].as_array().unwrap().len(), 1);
        assert!(run(&c, "git_show", json!({ "rev": "HEAD" })).unwrap()["show"].as_str().unwrap().contains("first"));
        for bad in ["--output=/tmp/x", "a..b", "x;rm"] {
            assert!(run(&c, "git_show", json!({ "rev": bad })).is_err(), "{bad}");
        }
        assert_eq!(run(&c, "get_changed_files", json!({})).unwrap()["files"][0]["path"], "a.txt");
        let blame = run(&c, "git_blame", json!({ "path": "a.txt", "start": 1, "end": 5 })).unwrap();
        assert!(blame["blame"].as_str().unwrap().contains("two"));
        let br = run(&c, "git_branch", json!({ "includeTags": true })).unwrap();
        assert_eq!(br["current"], "main");
        assert!(br["tags"].is_array());
    }
}
