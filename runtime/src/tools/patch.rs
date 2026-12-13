//! Unified diff and line-number-free patch envelope parsing and 4-pass lenient application.
//! Context must match uniquely within its anchor scope; all hunks must apply.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Context(String),
    Remove(String),
    Add(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    /// Optional scope anchor text from `@@ <anchor>` (e.g. `@@ fn foo()`).
    pub anchor: Option<String>,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePatch {
    /// `None` means /dev/null (file creation or deletion).
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub hunks: Vec<Hunk>,
    pub no_newline_at_end: bool,
}

fn strip_prefix(p: &str) -> Option<String> {
    let p = p.split('\t').next().unwrap_or(p).trim();
    if p == "/dev/null" {
        return None;
    }
    Some(p.strip_prefix("a/").or_else(|| p.strip_prefix("b/")).unwrap_or(p).to_owned())
}

fn parse_range(s: &str) -> Result<usize, String> {
    let start = s.split(',').next().unwrap_or(s);
    start.parse::<usize>().map_err(|_| format!("bad hunk range '{s}'"))
}

pub fn parse(text: &str) -> Result<Vec<FilePatch>, String> {
    if text.contains("*** Begin Patch") || text.lines().any(|l| l.starts_with("*** Update File:") || l.starts_with("*** Add File:") || l.starts_with("*** Delete File:")) {
        return parse_envelope(text);
    }
    let mut out: Vec<FilePatch> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(old) = line.strip_prefix("--- ") {
            let new = lines.next().and_then(|l| l.strip_prefix("+++ ")).ok_or("expected '+++' after '---'")?;
            out.push(FilePatch { old_path: strip_prefix(old), new_path: strip_prefix(new), hunks: Vec::new(), no_newline_at_end: false });
        } else if let Some(h) = line.strip_prefix("@@ ") {
            let fp = out.last_mut().ok_or("hunk before file header")?;
            let (ranges, rest) = h.split_once(" @@").unwrap_or((h, ""));
            let mut parts = ranges.split_whitespace();
            let old = parts.next().and_then(|p| p.strip_prefix('-')).ok_or("bad hunk header")?;
            let anchor = Some(rest.trim().to_owned()).filter(|s| !s.is_empty());
            let mut hunk = Hunk { old_start: parse_range(old)?, anchor, lines: Vec::new() };
            while let Some(l) = lines.peek() {
                if l.starts_with("@@ ") || l.starts_with("--- ") || l.starts_with("diff ") {
                    break;
                }
                let l = lines.next().unwrap_or_default();
                match l.chars().next() {
                    Some(' ') => hunk.lines.push(Line::Context(l[1..].to_owned())),
                    Some('-') => hunk.lines.push(Line::Remove(l[1..].to_owned())),
                    Some('+') => hunk.lines.push(Line::Add(l[1..].to_owned())),
                    Some('\\') => fp.no_newline_at_end = true,
                    None => hunk.lines.push(Line::Context(String::new())),
                    _ => return Err(format!("unexpected line in hunk: {l}")),
                }
            }
            fp.hunks.push(hunk);
        }
    }
    if out.is_empty() {
        return Err("no file headers ('--- a/path' / '+++ b/path' or '*** Update File: path') found".into());
    }
    Ok(out)
}

/// Parses Codex-style line-number-free patch envelopes (`*** Begin Patch` … `*** End Patch`).
fn parse_envelope(text: &str) -> Result<Vec<FilePatch>, String> {
    let mut out: Vec<FilePatch> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line == "*** Begin Patch" || line == "*** End Patch" || line.is_empty() {
            continue;
        }
        if let Some(p) = line.strip_prefix("*** Add File:") {
            let path = p.trim().to_owned();
            let mut hunk = Hunk { old_start: 0, anchor: None, lines: Vec::new() };
            while let Some(l) = lines.peek() {
                if l.starts_with("*** ") {
                    break;
                }
                let l = lines.next().unwrap_or_default();
                hunk.lines.push(Line::Add(l.strip_prefix('+').unwrap_or(l).to_owned()));
            }
            out.push(FilePatch { old_path: None, new_path: Some(path), hunks: vec![hunk], no_newline_at_end: false });
        } else if let Some(p) = line.strip_prefix("*** Delete File:") {
            let path = p.trim().to_owned();
            out.push(FilePatch { old_path: Some(path), new_path: None, hunks: Vec::new(), no_newline_at_end: false });
        } else if let Some(p) = line.strip_prefix("*** Update File:") {
            let path = p.trim().to_owned();
            let mut fp = FilePatch { old_path: Some(path.clone()), new_path: Some(path), hunks: Vec::new(), no_newline_at_end: false };
            let mut cur: Option<Hunk> = None;
            while let Some(l) = lines.peek() {
                if l.starts_with("*** ") {
                    break;
                }
                let l = lines.next().unwrap_or_default();
                if let Some(rest) = l.strip_prefix("@@") {
                    if let Some(h) = cur.take() {
                        if !h.lines.is_empty() {
                            fp.hunks.push(h);
                        }
                    }
                    let anchor = Some(rest.trim().to_owned()).filter(|s| !s.is_empty());
                    cur = Some(Hunk { old_start: 1, anchor, lines: Vec::new() });
                    continue;
                }
                let h = cur.get_or_insert_with(|| Hunk { old_start: 1, anchor: None, lines: Vec::new() });
                match l.chars().next() {
                    Some(' ') => h.lines.push(Line::Context(l[1..].to_owned())),
                    Some('-') => h.lines.push(Line::Remove(l[1..].to_owned())),
                    Some('+') => h.lines.push(Line::Add(l[1..].to_owned())),
                    None => h.lines.push(Line::Context(String::new())),
                    _ => h.lines.push(Line::Context(l.to_owned())),
                }
            }
            if let Some(h) = cur.filter(|h| !h.lines.is_empty()) {
                fp.hunks.push(h);
            }
            out.push(fp);
        }
    }
    if out.is_empty() {
        return Err("empty patch envelope".into());
    }
    Ok(out)
}

fn normalize_unicode(s: &str) -> String {
    s.trim()
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .replace(['\u{2013}', '\u{2014}'], "-")
        .replace('\u{00A0}', " ")
}

#[derive(Clone, Copy)]
enum Pass {
    Exact,
    TrimEnd,
    TrimBoth,
    Unicode,
}

fn line_eq(a: &str, b: &str, pass: Pass) -> bool {
    match pass {
        Pass::Exact => a == b,
        Pass::TrimEnd => a.trim_end() == b.trim_end(),
        Pass::TrimBoth => a.trim() == b.trim(),
        Pass::Unicode => normalize_unicode(a) == normalize_unicode(b),
    }
}

fn leading_ws(s: &str) -> &str {
    &s[..s.len() - s.trim_start().len()]
}

fn find_anchor(lines: &[String], anchor: &str) -> usize {
    let a = anchor.trim();
    lines
        .iter()
        .position(|l| l.trim() == a || l.contains(a))
        .unwrap_or(0)
}

/// Applies hunks to `original` using 4-pass progressive lenient matching (exact → trim-end →
/// trim-both with indentation preservation → Unicode normalization) while enforcing uniqueness
/// within the anchor scope and verifying every hunk applies.
pub fn apply(original: &str, fp: &FilePatch) -> Result<String, String> {
    let crlf = original.contains("\r\n");
    let had_trailing_nl = original.is_empty() || original.ends_with('\n');
    let mut lines: Vec<String> = original.lines().map(str::to_owned).collect();
    let mut shift: isize = 0;
    let mut applied = 0usize;
    for (n, h) in fp.hunks.iter().enumerate() {
        let old: Vec<&str> = h
            .lines
            .iter()
            .filter_map(|l| match l {
                Line::Context(s) | Line::Remove(s) => Some(s.as_str()),
                Line::Add(_) => None,
            })
            .collect();
        let mut new: Vec<String> = h
            .lines
            .iter()
            .filter_map(|l| match l {
                Line::Context(s) | Line::Add(s) => Some(s.clone()),
                Line::Remove(_) => None,
            })
            .collect();
        let expected = ((h.old_start.max(1) - 1) as isize + shift).max(0) as usize;
        let search_start = h.anchor.as_deref().map_or(0, |a| find_anchor(&lines, a));
        let mut chosen: Option<(usize, Pass)> = None;
        if old.is_empty() {
            chosen = Some((expected.min(lines.len()), Pass::Exact));
        } else {
            for pass in [Pass::Exact, Pass::TrimEnd, Pass::TrimBoth, Pass::Unicode] {
                let matches_at = |i: usize| {
                    i + old.len() <= lines.len() && lines[i..i + old.len()].iter().zip(&old).all(|(a, b)| line_eq(a, b, pass))
                };
                if h.anchor.is_none() && matches_at(expected) {
                    chosen = Some((expected, pass));
                    break;
                }
                let max_i = lines.len().saturating_sub(old.len());
                let scoped: Vec<usize> = (search_start..=max_i).filter(|&i| matches_at(i)).collect();
                let found = if !scoped.is_empty() || search_start == 0 {
                    scoped
                } else {
                    (0..=max_i).filter(|&i| matches_at(i)).collect()
                };
                match found.len() {
                    1 => {
                        chosen = Some((found[0], pass));
                        break;
                    }
                    0 => continue,
                    k => return Err(format!("hunk {} matches {} places; add more context lines or a scope anchor", n + 1, k)),
                }
            }
        }
        let Some((pos, pass)) = chosen else {
            return Err(format!(
                "hunk {} (at line {}) does not match the file; read the file again and regenerate the patch",
                n + 1,
                h.old_start
            ));
        };
        // On TrimBoth/Unicode passes, preserve the target file's base indentation delta.
        if matches!(pass, Pass::TrimBoth | Pass::Unicode) && !old.is_empty() {
            let file_indent = leading_ws(&lines[pos]).to_owned();
            let old_indent = leading_ws(old[0]);
            if file_indent != old_indent {
                for l in &mut new {
                    if !l.trim().is_empty() {
                        if let Some(rest) = l.strip_prefix(old_indent) {
                            *l = format!("{file_indent}{rest}");
                        }
                    }
                }
            }
        }
        shift += new.len() as isize - old.len() as isize;
        lines.splice(pos..pos + old.len(), new);
        applied += 1;
    }
    if applied != fp.hunks.len() {
        return Err(format!("applied {applied} of {} hunks", fp.hunks.len()));
    }
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut s = lines.join(nl);
    if !lines.is_empty() && had_trailing_nl && !fp.no_newline_at_end {
        s.push_str(nl);
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIG: &str = "a\nb\nc\nd\ne\n";

    #[test]
    fn parses_and_applies_shifted_hunks() {
        let p = parse("--- a/f.txt\n+++ b/f.txt\n@@ -2,2 +2,2 @@\n b\n-c\n+C\n@@ -5,1 +5,2 @@\n e\n+f\n").unwrap();
        assert_eq!(p[0].old_path.as_deref(), Some("f.txt"));
        assert_eq!(apply(ORIG, &p[0]).unwrap(), "a\nb\nC\nd\ne\nf\n");
        // Same patch still applies when lines were inserted above (position search).
        assert_eq!(apply("x\ny\na\nb\nc\nd\ne\n", &p[0]).unwrap(), "x\ny\na\nb\nC\nd\ne\nf\n");
    }

    #[test]
    fn rejects_mismatch_and_ambiguity_and_handles_creation() {
        let p = parse("--- a/f\n+++ b/f\n@@ -1,1 +1,1 @@\n-zzz\n+y\n").unwrap();
        assert!(apply(ORIG, &p[0]).unwrap_err().contains("does not match"));
        let p = parse("--- a/f\n+++ b/f\n@@ -9,1 +9,1 @@\n-x\n+y\n").unwrap();
        assert!(apply("x\nq\nx\n", &p[0]).unwrap_err().contains("2 places"));
        let p = parse("--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n").unwrap();
        assert_eq!(p[0].old_path, None);
        assert_eq!(apply("", &p[0]).unwrap(), "one\ntwo\n");
    }

    #[test]
    fn preserves_crlf() {
        let p = parse("--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n").unwrap();
        assert_eq!(apply("a\r\nz\r\n", &p[0]).unwrap(), "b\r\nz\r\n");
    }

    #[test]
    fn parses_codex_envelope_and_four_pass_lenient_matching() {
        let src = "fn dev() {\n    let timeout = 30;\n}\nfn prod() {\n    let timeout = 30;\n}\n";
        let env = "*** Begin Patch\n*** Update File: cfg.rs\n@@ fn prod() {\n-let timeout = 30;\n+let timeout = 60;\n*** End Patch\n";
        let ps = parse(env).unwrap();
        assert_eq!(ps.len(), 1);
        let out = apply(src, &ps[0]).unwrap();
        assert!(out.contains("fn dev() {\n    let timeout = 30;\n}"));
        assert!(out.contains("fn prod() {\n    let timeout = 60;\n}"));
        // Unicode curly quotes pass
        let curly = "let msg = \"hi\";\n";
        let p = parse("--- a/f\n+++ b/f\n@@ -1 +1 @@\n-let msg = \u{201C}hi\u{201D};\n+let msg = \"bye\";\n").unwrap();
        assert_eq!(apply(curly, &p[0]).unwrap(), "let msg = \"bye\";\n");
    }
}
