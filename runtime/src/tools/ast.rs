//! Tree-sitter structural AST search and syntax-validated rewrite tools (`ast_search`, `ast_replace`).

use super::edit::{Change, commit};
use super::schema::{int, object, path};
use super::{Permission, ToolCtx, ToolDef, ToolError, ToolErrorKind, ToolResult, parse, tool};
use crate::context::symbols::{has_syntax_error, parser_lang};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use streaming_iterator::StreamingIterator;
use tree_sitter::{Node, Parser, Query, QueryCursor};

const MAX_AST_HITS: usize = 100;

pub fn tools() -> Vec<ToolDef> {
    use Permission::{Read, Write};
    vec![
        tool(
            "ast_search",
            "Search code structurally using Tree-sitter: either by `nodeKind` (e.g. call_expression, function_item, arrow_function) with optional `contains` text filter, or by a Tree-sitter S-expression `query`.",
            Read,
            || {
                object(
                    json!({
                        "nodeKind": { "type": "string", "description": "Tree-sitter node kind to match (e.g. call_expression, function_item)" },
                        "contains": { "type": "string", "description": "Optional substring the matched node text must contain" },
                        "query": { "type": "string", "description": "Optional Tree-sitter S-expression query (captures @match or first capture)" },
                        "path": path("Optional single file path"),
                        "glob": { "type": "string", "description": "Optional file glob filter, e.g. src/**/*.rs" },
                        "limit": int("Max matches (default 40, max 100)", 1)
                    }),
                    &[],
                )
            },
            ast_search,
        ),
        tool(
            "ast_replace",
            "Structurally replace matching Tree-sitter AST nodes in a file (matched by `nodeKind` + exact `matchText`, or Tree-sitter `query` capture). Validates syntax before writing.",
            Write,
            || {
                object(
                    json!({
                        "path": path("File path"),
                        "nodeKind": { "type": "string", "description": "Tree-sitter node kind to replace" },
                        "matchText": { "type": "string", "description": "Exact node source text to match (trimmed)" },
                        "query": { "type": "string", "description": "Optional Tree-sitter S-expression query (replaces @target or first capture)" },
                        "replacement": { "type": "string", "description": "Replacement code" }
                    }),
                    &["path", "replacement"],
                )
            },
            ast_replace,
        ),
    ]
}

fn collect_nodes_by_kind<'a>(node: Node<'a>, kind: &str, out: &mut Vec<Node<'a>>) {
    if node.kind() == kind {
        out.push(node);
    }
    let mut cur = node.walk();
    for child in node.children(&mut cur) {
        collect_nodes_by_kind(child, kind, out);
    }
}

struct AstHit {
    start_byte: usize,
    end_byte: usize,
    start_line: u32,
    end_line: u32,
    kind: String,
    text: String,
}

fn find_matches(
    lang: crate::context::symbols::Lang,
    source: &str,
    node_kind: Option<&str>,
    contains: Option<&str>,
    exact_trimmed: Option<&str>,
    query_src: Option<&str>,
) -> Result<Vec<AstHit>, ToolError> {
    let mut parser = Parser::new();
    parser.set_language(&lang.grammar()).map_err(|e| ToolError::new(ToolErrorKind::Failed, format!("tree-sitter language error: {e}")))?;
    let Some(tree) = parser.parse(source, None) else {
        return Ok(Vec::new());
    };
    let mut hits = Vec::new();
    if let Some(q_str) = query_src.filter(|s| !s.trim().is_empty()) {
        let query = Query::new(&lang.grammar(), q_str).map_err(|e| ToolError::invalid(format!("invalid Tree-sitter query: {e}")))?;
        let names = query.capture_names();
        let target_idx = names.iter().position(|n| *n == "target" || *n == "match").unwrap_or(0) as u32;
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&query, tree.root_node(), source.as_bytes());
        while let Some(m) = matches.next() {
            for cap in m.captures() {
                if cap.index != target_idx {
                    continue;
                }
                let n = cap.node;
                let Ok(txt) = n.utf8_text(source.as_bytes()) else { continue };
                if let Some(sub) = contains {
                    if !txt.contains(sub) {
                        continue;
                    }
                }
                if let Some(ex) = exact_trimmed {
                    if txt.trim() != ex.trim() {
                        continue;
                    }
                }
                hits.push(AstHit {
                    start_byte: n.start_byte(),
                    end_byte: n.end_byte(),
                    start_line: n.start_position().row as u32 + 1,
                    end_line: n.end_position().row as u32 + 1,
                    kind: n.kind().to_owned(),
                    text: txt.to_owned(),
                });
            }
        }
    } else if let Some(kind) = node_kind.filter(|s| !s.trim().is_empty()) {
        let mut nodes = Vec::new();
        collect_nodes_by_kind(tree.root_node(), kind, &mut nodes);
        for n in nodes {
            let Ok(txt) = n.utf8_text(source.as_bytes()) else { continue };
            if let Some(sub) = contains {
                if !txt.contains(sub) {
                    continue;
                }
            }
            if let Some(ex) = exact_trimmed {
                if txt.trim() != ex.trim() {
                    continue;
                }
            }
            hits.push(AstHit {
                start_byte: n.start_byte(),
                end_byte: n.end_byte(),
                start_line: n.start_position().row as u32 + 1,
                end_line: n.end_position().row as u32 + 1,
                kind: n.kind().to_owned(),
                text: txt.to_owned(),
            });
        }
    } else {
        return Err(ToolError::invalid("provide either `nodeKind` or `query`"));
    }
    Ok(hits)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AstSearchIn {
    node_kind: Option<String>,
    contains: Option<String>,
    query: Option<String>,
    path: Option<String>,
    glob: Option<String>,
    limit: Option<usize>,
}

fn ast_search(c: &ToolCtx, input: Value) -> ToolResult {
    let i: AstSearchIn = parse(input)?;
    let limit = i.limit.unwrap_or(40).clamp(1, MAX_AST_HITS);
    let glob = match i.glob.as_deref().filter(|g| !g.trim().is_empty()) {
        Some(g) => Some(globset::Glob::new(g).map_err(|e| ToolError::invalid(format!("bad glob: {e}")))?.compile_matcher()),
        None => None,
    };
    let targets: Vec<(PathBuf, String, String)> = if let Some(p) = i.path.as_deref().filter(|s| !s.trim().is_empty()) {
        let (abs, rel) = c.resolve_read(p)?;
        let content = std::fs::read_to_string(&abs).map_err(|e| ToolError::io(e, &rel))?;
        vec![(abs, rel, content)]
    } else {
        let ws = c.workspace.read().expect("workspace lock");
        let w = ws.as_ref().ok_or_else(|| ToolError::new(ToolErrorKind::Failed, "no workspace is open"))?;
        w.index
            .files()
            .filter(|f| glob.as_ref().is_none_or(|g| g.is_match(&f.rel)))
            .filter_map(|f| Some((w.index.root().join(&f.rel), f.rel.clone(), f.content.as_deref()?.to_owned())))
            .collect()
    };
    let mut results = Vec::new();
    for (abs, rel, content) in targets {
        c.check_cancel()?;
        let Some(lang) = parser_lang(&abs) else { continue };
        let hits = find_matches(lang, &content, i.node_kind.as_deref(), i.contains.as_deref(), None, i.query.as_deref())?;
        for h in hits {
            let preview: String = h.text.chars().take(240).collect();
            results.push(json!({
                "path": rel,
                "startLine": h.start_line,
                "endLine": h.end_line,
                "kind": h.kind,
                "text": preview
            }));
            if results.len() >= limit {
                return Ok(json!({ "matches": results, "truncated": true }));
            }
        }
    }
    Ok(json!({ "matches": results, "truncated": false }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AstReplaceIn {
    path: String,
    node_kind: Option<String>,
    match_text: Option<String>,
    query: Option<String>,
    replacement: String,
}

fn ast_replace(c: &ToolCtx, input: Value) -> ToolResult {
    let i: AstReplaceIn = parse(input)?;
    let (abs, rel) = c.resolve_write_existing(&i.path)?;
    let lang =
        parser_lang(&abs).ok_or_else(|| ToolError::invalid(format!("no Tree-sitter parser for {rel}; use replace_text or apply_patch")))?;
    let before = std::fs::read_to_string(&abs).map_err(|e| ToolError::io(e, &rel))?;
    let mut hits = find_matches(lang, &before, i.node_kind.as_deref(), None, i.match_text.as_deref(), i.query.as_deref())?;
    if hits.is_empty() {
        return Err(ToolError::new(ToolErrorKind::NoMatch, format!("no matching AST nodes found in {rel}")));
    }
    // Sort descending by start_byte and drop nested overlaps so splices stay valid.
    hits.sort_by_key(|h| std::cmp::Reverse(h.start_byte));
    let mut non_overlapping = Vec::new();
    let mut min_start = usize::MAX;
    for h in hits {
        if h.end_byte <= min_start {
            min_start = h.start_byte;
            non_overlapping.push(h);
        }
    }
    let had_err = has_syntax_error(lang, &before);
    let mut after = before.clone();
    for h in &non_overlapping {
        after.replace_range(h.start_byte..h.end_byte, &i.replacement);
    }
    if !had_err && has_syntax_error(lang, &after) {
        return Err(ToolError::invalid(format!("ast_replace in {rel} introduced a syntax error; file not modified")));
    }
    let mut out = commit(c, "ast_replace", vec![Change { abs, rel, before: Some(before), after: Some(after) }])?;
    out["replaced"] = json!(non_overlapping.len());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ctx, run};
    use super::*;

    #[test]
    fn ast_search_and_replace_validates_syntax() {
        let c = ctx(&[("lib.rs", "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\nfn main() {\n    let x = add(1, 2);\n}\n")]);
        let found = run(&c, "ast_search", json!({ "nodeKind": "call_expression", "contains": "add(" })).unwrap();
        assert_eq!(found["matches"].as_array().unwrap().len(), 1);
        assert_eq!(found["matches"][0]["startLine"], 5);
        // Valid structural replacement
        let rep = run(
            &c,
            "ast_replace",
            json!({ "path": "lib.rs", "nodeKind": "call_expression", "matchText": "add(1, 2)", "replacement": "add(10, 20)" }),
        )
        .unwrap();
        assert_eq!(rep["replaced"], 1);
        assert!(std::fs::read_to_string(c.root.join("lib.rs")).unwrap().contains("add(10, 20)"));
        // Invalid syntax replacement is rejected and leaves file untouched
        let err = run(
            &c,
            "ast_replace",
            json!({ "path": "lib.rs", "nodeKind": "call_expression", "matchText": "add(10, 20)", "replacement": "add(10, (" }),
        )
        .unwrap_err();
        assert!(err.message.contains("syntax error"));
    }
}
