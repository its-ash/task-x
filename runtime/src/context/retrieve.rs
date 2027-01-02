//! Ranks indexed files for a request and selects small, deduplicated code ranges within a token budget.

use super::index::{FileEntry, Index};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const DEFAULT_BUDGET_TOKENS: usize = 8_000;
const CHARS_PER_TOKEN: usize = 4;
const WINDOW_LINES: usize = 12;
const MAX_SNIPPET_LINES: u32 = 80;
const MAX_CANDIDATE_FILES: usize = 40;
const MAX_QUERY_TERMS: usize = 48;
const MAX_RELATED: usize = 6;
const MAX_PER_FILE: usize = 3;
const MAX_EXCERPTS: usize = 12;
const MAX_EXCERPT_BYTES: usize = 3200;
const QUERY_MATCH: &str = "matches query terms";

const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "this",
    "that",
    "from",
    "into",
    "what",
    "where",
    "when",
    "how",
    "why",
    "does",
    "should",
    "can",
    "could",
    "would",
    "please",
    "add",
    "fix",
    "make",
    "use",
    "using",
    "code",
    "file",
    "files",
    "function",
    "method",
    "class",
    "all",
    "are",
    "not",
    "but",
    "you",
    "our",
    "its",
    "it's",
    "has",
    "have",
    "get",
    "set",
    "new",
    "out",
    "let",
    "var",
    "via",
    "then",
    "than",
    "also",
    "some",
    "any",
    "need",
    "want",
    "work",
    "works",
    "change",
    "update",
    "implement",
    "create",
    "test",
    "tests",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub text: String,
    pub score: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retrieval {
    pub terms: Vec<String>,
    pub snippets: Vec<Snippet>,
    pub files_considered: usize,
    pub budget_tokens: usize,
    pub used_tokens: usize,
}

/// Lowercased query terms, including camelCase / snake_case parts of identifiers.
pub fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let add = |out: &mut Vec<String>, t: String| {
        if out.len() < MAX_QUERY_TERMS && t.len() >= 3 && !STOPWORDS.contains(&t.as_str()) && !out.contains(&t) {
            out.push(t);
        }
    };
    for word in query.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if out.len() == MAX_QUERY_TERMS {
            break;
        }
        if word.is_empty() {
            continue;
        }
        add(&mut out, word.to_lowercase());
        let mut cur = String::new();
        let mut prev_lower = false;
        for c in word.chars() {
            if (c == '_' || (c.is_uppercase() && prev_lower)) && !cur.is_empty() {
                add(&mut out, std::mem::take(&mut cur).to_lowercase());
            }
            if c != '_' {
                cur.push(c);
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
        }
        if !cur.is_empty() && cur.len() < word.len() {
            add(&mut out, cur.to_lowercase());
        }
    }
    out
}

struct Candidate<'a> {
    file: &'a FileEntry,
    score: f32,
    ranges: Vec<(u32, u32, f32, String)>,
}

fn line_slice(content: &str, start: u32, end: u32) -> String {
    content.lines().skip(start as usize - 1).take((end - start + 1) as usize).collect::<Vec<_>>().join("\n")
}

pub(crate) fn fit_excerpt(s: &mut Snippet, room: usize, terms: &[String]) -> bool {
    if s.text.trim().is_empty() {
        return false;
    }
    if s.text.len() <= room {
        return true;
    }
    let lines: Vec<_> = s.text.split('\n').collect();
    let anchor = if s.reason == QUERY_MATCH {
        lines
            .iter()
            .enumerate()
            .max_by_key(|(i, line)| {
                let lower = line.to_lowercase();
                (terms.iter().filter(|t| lower.contains(t.as_str())).count(), std::cmp::Reverse(*i))
            })
            .map_or(0, |(i, _)| i)
    } else {
        0
    };
    if lines[anchor].len() > room {
        return false;
    }
    let mut start = anchor;
    let mut end = anchor;
    let mut remaining = room - lines[anchor].len();
    loop {
        let before = start > 0 && lines[start - 1].len() < remaining;
        let after = end + 1 < lines.len() && lines[end + 1].len() < remaining;
        if before && (!after || anchor - start < end - anchor) {
            start -= 1;
            remaining -= lines[start].len() + 1;
        } else if after {
            end += 1;
            remaining -= lines[end].len() + 1;
        } else {
            break;
        }
    }
    s.end_line = s.start_line + end as u32;
    s.start_line += start as u32;
    s.text = lines[start..=end].join("\n");
    !s.text.trim().is_empty()
}

pub struct Options<'a> {
    pub budget_tokens: usize,
    pub focus_paths: &'a [String],
}

pub fn retrieve(index: &Index, query: &str, opts: &Options) -> Retrieval {
    let terms = terms(query);
    let focus: HashSet<&str> = opts.focus_paths.iter().map(String::as_str).collect();
    // Secret-looking files (`.env`, keys, credentials) never go into automatic context; the model
    // can still read one on purpose with read_file, which the user sees.
    let texts: Vec<_> = index.files().filter(|f| f.content.is_some() && !super::index::is_secret(&f.rel)).collect();
    let n = texts.len().max(1) as f32;
    let avg_bytes = (texts.iter().map(|f| f.size).sum::<u64>() as f32 / n).max(1.0);
    let mut idf = HashMap::new();
    let mut scores = vec![0.0; texts.len()];
    for term in &terms {
        let hits = index.occurrences(term, &texts);
        let weight = ((n + 1.0) / (hits.len() as f32 + 0.5)).ln();
        idf.insert(term.as_str(), weight);
        for &(i, count) in hits.iter() {
            let norm = 1.2 * (0.25 + 0.75 * texts[i].size as f32 / avg_bytes);
            scores[i] += weight * 2.2 * count as f32 / (count as f32 + norm);
        }
    }
    let mut cands: Vec<Candidate> = Vec::new();
    for (f, mut score) in texts.into_iter().zip(scores) {
        let mut ranges = Vec::new();
        let path_lower = f.rel.to_lowercase();
        for t in &terms {
            if path_lower.split(['/', '.', '-', '_']).any(|seg| seg == t) {
                score += 4.0 * idf[t.as_str()];
            } else if path_lower.contains(t.as_str()) {
                score += 1.5 * idf[t.as_str()];
            }
        }
        for s in &f.symbols.definitions {
            let name = s.name.to_lowercase();
            let exact = terms.contains(&name);
            let partial = !exact && name.len() >= 4 && terms.iter().any(|t| name.contains(t.as_str()));
            if exact || partial {
                let w: f32 = if exact { 20.0 } else { 3.0 };
                let end = s.end_line.min(s.start_line + MAX_SNIPPET_LINES - 1);
                ranges.push((s.start_line, end, w, format!("defines {} `{}`", s.kind, s.name)));
            }
        }
        ranges.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
        ranges.truncate(MAX_PER_FILE);
        if let Some(r) = ranges.first() {
            score += r.2;
        }
        if focus.contains(f.rel.as_str()) {
            score += 8.0;
        }
        if score > 0.0 {
            cands.push(Candidate { file: f, score, ranges });
        }
    }
    cands.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.file.rel.cmp(&b.file.rel)));
    cands.truncate(MAX_CANDIDATE_FILES);
    let files_considered = cands.len();
    for c in cands.iter_mut().filter(|c| c.ranges.is_empty()) {
        let mut best = (0, 0.0);
        for (i, line) in c.file.lower().lines().enumerate() {
            let hits: f32 = terms.iter().filter(|t| line.contains(t.as_str())).map(|t| idf[t.as_str()]).sum();
            if hits > best.1 {
                best = (i as u32 + 1, hits);
            }
        }
        if best.0 > 0 {
            let radius = WINDOW_LINES as u32;
            c.ranges.push((best.0.saturating_sub(radius).max(1), best.0 + radius, best.1, QUERY_MATCH.into()));
        } else {
            let reason = if focus.contains(c.file.rel.as_str()) { "open in editor" } else { "matches path" };
            c.ranges.push((1, WINDOW_LINES as u32, 1.0, reason.into()));
        }
    }

    // Ranges per file: (start, end, score, reason). Related definitions are added for top files.
    let mut picked: BTreeMap<String, Vec<(u32, u32, f32, String)>> = BTreeMap::new();
    let mut seen_defs: HashSet<(String, u32)> = HashSet::new();
    let mut related = 0;
    for (rank, c) in cands.iter().enumerate() {
        let base = c.score / (rank as f32 + 1.0);
        let entry = picked.entry(c.file.rel.clone()).or_default();
        for (s, e, w, why) in &c.ranges {
            entry.push((*s, *e, base + w, why.clone()));
            seen_defs.insert((c.file.rel.clone(), *s));
        }
        if rank >= 5 || related >= MAX_RELATED {
            continue;
        }
        let Some(text) = c.file.content.as_deref() else { continue };
        let local: HashSet<&str> = text
            .lines()
            .enumerate()
            .take(c.ranges.iter().map(|r| r.1 as usize).max().unwrap_or_default())
            .filter(|(i, _)| c.ranges.iter().any(|r| (r.0..=r.1).contains(&(*i as u32 + 1))))
            .flat_map(|(_, line)| line.split(|ch: char| !ch.is_alphanumeric() && ch != '_'))
            .collect();
        for name in &c.file.symbols.references {
            if !local.contains(name.as_str()) {
                continue;
            }
            if related >= MAX_RELATED {
                break;
            }
            let defs = index.definitions(name);
            if defs.len() != 1 {
                continue; // Skip unknown and ambiguous names.
            }
            let (path, s) = &defs[0];
            if super::index::is_secret(path) || !seen_defs.insert((path.clone(), s.start_line)) {
                continue;
            }
            related += 1;
            let end = s.end_line.min(s.start_line + MAX_SNIPPET_LINES - 1);
            picked.entry(path.clone()).or_default().push((
                s.start_line,
                end,
                base * 0.4,
                format!("definition of `{name}` used by {}", c.file.rel),
            ));
        }
    }

    let mut snippets: Vec<Snippet> = Vec::new();
    for (path, mut ranges) in picked {
        let Some(content) = index.get(&path).and_then(|f| f.content.as_deref()) else { continue };
        let total = content.lines().count() as u32;
        ranges.sort_by_key(|r| r.0);
        let mut merged: Vec<(u32, u32, f32, String)> = Vec::new();
        for (s, e, sc, why) in ranges {
            let e = e.min(total.max(1));
            match merged.last_mut() {
                Some(last) if s <= last.1 + 1 => {
                    last.1 = last.1.max(e);
                    if sc > last.2 {
                        last.2 = sc;
                        last.3 = why;
                    }
                }
                _ => merged.push((s, e, sc, why)),
            }
        }
        for (s, e, sc, why) in merged {
            if s <= e && s <= total {
                snippets.push(Snippet {
                    text: line_slice(content, s, e),
                    path: path.clone(),
                    start_line: s,
                    end_line: e,
                    score: sc,
                    reason: why,
                });
            }
        }
    }
    snippets.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| (&a.path, a.start_line).cmp(&(&b.path, b.start_line))));
    let budget_chars = opts.budget_tokens.saturating_mul(CHARS_PER_TOKEN);
    let mut used = 0;
    let mut selected = Vec::new();
    let mut by_file: HashMap<String, usize> = HashMap::new();
    let mut rounds = std::array::from_fn::<_, MAX_PER_FILE, _>(|_| Vec::new());
    for snippet in snippets {
        let rank = by_file.entry(snippet.path.clone()).or_default();
        if let Some(round) = rounds.get_mut(*rank) {
            round.push(snippet);
            *rank += 1;
        }
    }
    for mut excerpt in rounds.into_iter().flatten() {
        if selected.len() == MAX_EXCERPTS {
            break;
        }
        let header = excerpt.path.len() + excerpt.reason.len() + 36;
        let room = budget_chars.saturating_sub(used + header).min(MAX_EXCERPT_BYTES);
        if !fit_excerpt(&mut excerpt, room, &terms) {
            continue;
        }
        used += header + excerpt.text.len();
        selected.push(excerpt);
    }
    let snippets = selected;
    Retrieval { terms, snippets, files_considered, budget_tokens: opts.budget_tokens, used_tokens: used.div_ceil(CHARS_PER_TOKEN) }
}

#[cfg(test)]
mod tests {
    use super::super::index::tests::temp_repo;
    use super::*;

    #[test]
    fn splits_identifiers_and_drops_stopwords() {
        assert_eq!(terms("Fix the parseConfig in load_settings"), ["parseconfig", "parse", "config", "load_settings", "load", "settings"]);
    }

    #[test]
    fn ranks_symbol_definitions_and_adds_related_definitions_within_budget() {
        let root = temp_repo(&[
            (
                "src/config.rs",
                "use crate::util::normalize_path;\n\npub fn parse_config(s: &str) -> Config {\n    normalize_path(s);\n    Config\n}\n",
            ),
            ("src/util.rs", "pub fn normalize_path(s: &str) -> String {\n    s.to_string()\n}\n"),
            ("src/other.rs", "pub fn unrelated() {}\n"),
            ("README.md", "nothing here\n"),
        ]);
        let mut idx = Index::new(root.clone(), &[]).unwrap();
        idx.refresh();
        let r = retrieve(&idx, "why does parse_config fail?", &Options { budget_tokens: 1000, focus_paths: &[] });
        assert_eq!(r.snippets[0].path, "src/config.rs");
        assert_eq!((r.snippets[0].start_line, r.snippets[0].end_line), (3, 6));
        assert!(r.snippets[0].reason.contains("parse_config"));
        let rel = r.snippets.iter().find(|s| s.path == "src/util.rs").expect("related definition");
        assert!(rel.reason.contains("normalize_path"));
        assert!(!r.snippets.iter().any(|s| s.path == "src/other.rs"));
        let tiny = retrieve(&idx, "parse_config", &Options { budget_tokens: 10, focus_paths: &[] });
        assert!(tiny.used_tokens <= 10);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn excerpts_diversify_files_and_keep_matching_lines_within_budget() {
        let noise = "unrelated padding to force a narrow search window\n".repeat(12);
        let root = temp_repo(&[
            ("a.rs", "pub fn parse_one() {}\n\npub fn parse_two() {}\n\npub fn parse_three() {}\n\npub fn parse_four() {}\n"),
            ("b.rs", "pub fn parse_five() {}\n"),
            ("notes.md", &format!("{noise}unique_needle 🦀\n{noise}")),
        ]);
        let mut idx = Index::new(root.clone(), &[]).unwrap();
        idx.refresh();
        let r = retrieve(&idx, "parse", &Options { budget_tokens: 800, focus_paths: &[] });
        assert_ne!(r.snippets[0].path, r.snippets[1].path);
        assert!(r.snippets.iter().filter(|s| s.path == "a.rs").count() <= MAX_PER_FILE);
        let r = retrieve(&idx, "unique_needle", &Options { budget_tokens: 80, focus_paths: &[] });
        assert!(r.used_tokens <= 80);
        let s = &r.snippets[0];
        assert!(s.text.contains("unique_needle 🦀"));
        assert_eq!(s.text, line_slice(idx.get("notes.md").unwrap().content.as_ref().unwrap(), s.start_line, s.end_line));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn secret_files_never_reach_automatic_context() {
        let root = temp_repo(&[(".env", "STRIPE_KEY=sk_live_123\n"), ("src/pay.rs", "pub fn stripe_key() {}\n")]);
        let mut idx = Index::new(root.clone(), &[]).unwrap();
        idx.refresh();
        let focus = [".env".to_string()];
        let r = retrieve(&idx, "where is the stripe_key STRIPE_KEY set", &Options { budget_tokens: 1000, focus_paths: &focus });
        assert!(r.snippets.iter().any(|s| s.path == "src/pay.rs"));
        assert!(!r.snippets.iter().any(|s| s.path == ".env"), "not even when it is open in the editor");
        std::fs::remove_dir_all(root).ok();
    }
}
