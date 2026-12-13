//! Runtime system tools: workspace listening ports, tracked background processes, and task-scoped edit undo.

use super::schema::{int, object};
use super::{Permission, ToolCtx, ToolDef, ToolError, ToolErrorKind, ToolResult, parse, tool};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn tools() -> Vec<ToolDef> {
    use Permission::{Execute, Read, Write};
    vec![
        tool(
            "list_ports",
            "List TCP ports currently listened on by processes started by task-x or running in this workspace.",
            Read,
            || object(json!({}), &[]),
            list_ports,
        ),
        tool(
            "stop_port",
            "Stop a listening process reported by list_ports by its PID (refuses processes not listed).",
            Execute,
            || object(json!({ "pid": int("PID from list_ports", 2) }), &["pid"]),
            stop_port,
        ),
        tool(
            "list_processes",
            "List recent and running agent commands (id, taskId, command, pid, status, exitCode).",
            Read,
            || object(json!({}), &[]),
            list_processes,
        ),
        tool(
            "read_process_output",
            "Read captured stdout/stderr of a tracked process by id (from list_processes).",
            Read,
            || {
                object(
                    json!({
                        "id": { "type": "string", "description": "Process id from list_processes" },
                        "tailChars": int("Return at most the last N characters (default 12000)", 200)
                    }),
                    &["id"],
                )
            },
            read_process_output,
        ),
        tool(
            "stop_process",
            "Stop a running tracked process by its id (from list_processes).",
            Execute,
            || object(json!({ "id": { "type": "string", "description": "Process id from list_processes" } }), &["id"]),
            stop_process,
        ),
        tool(
            "undo_last_edit",
            "Atomically undo the latest file edit operation made in this task (or a specific operationId), preserving concurrent user edits.",
            Write,
            || object(json!({ "operationId": int("Optional operation id to undo (defaults to latest in this task)", 0) }), &[]),
            undo_last_edit,
        ),
    ]
}

fn list_ports(c: &ToolCtx, _: Value) -> ToolResult {
    Ok(crate::ports::list(Some(&c.root)))
}

#[derive(Deserialize)]
struct StopPortIn {
    pid: u32,
}

fn stop_port(c: &ToolCtx, input: Value) -> ToolResult {
    let i: StopPortIn = parse(input)?;
    crate::ports::stop(i.pid, Some(&c.root)).map_err(|e| ToolError::new(ToolErrorKind::Forbidden, e))
}

fn list_processes(_: &ToolCtx, _: Value) -> ToolResult {
    Ok(crate::procs::list())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProcOutputIn {
    id: String,
    tail_chars: Option<usize>,
}

fn read_process_output(_: &ToolCtx, input: Value) -> ToolResult {
    let i: ProcOutputIn = parse(input)?;
    let mut out = crate::procs::output(&i.id).map_err(|e| ToolError::new(ToolErrorKind::NotFound, e))?;
    let max = i.tail_chars.unwrap_or(12_000).clamp(200, 60_000);
    if let Some(s) = out["output"].as_str() {
        if s.len() > max {
            let mut cut = s.len() - max;
            while !s.is_char_boundary(cut) {
                cut += 1;
            }
            out["output"] = json!(format!("… [{} earlier bytes omitted]\n{}", cut, &s[cut..]));
            out["truncated"] = json!(true);
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct StopProcIn {
    id: String,
}

fn stop_process(_: &ToolCtx, input: Value) -> ToolResult {
    let i: StopProcIn = parse(input)?;
    let stopped = crate::procs::stop(&i.id).map_err(|e| ToolError::new(ToolErrorKind::NotFound, e))?;
    Ok(json!({ "id": i.id, "stopped": stopped }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndoIn {
    operation_id: Option<usize>,
}

fn undo_last_edit(c: &ToolCtx, input: Value) -> ToolResult {
    let i: UndoIn = parse(input)?;
    let id = match i.operation_id {
        Some(id) => {
            // Only allow undoing an operation that belongs to this task (when task_id is set).
            if let Some(tid) = c.task_id.as_deref() {
                let log = c.edits.lock().expect("edit log lock");
                let op = log.operations.get(id).ok_or_else(|| ToolError::new(ToolErrorKind::NotFound, format!("no operation {id}")))?;
                if op.task_id.as_deref() != Some(tid) {
                    return Err(ToolError::new(ToolErrorKind::Forbidden, format!("operation {id} belongs to another task")));
                }
            }
            id
        }
        None => {
            let log = c.edits.lock().expect("edit log lock");
            log.operations
                .iter()
                .rev()
                .find(|op| !op.undone && !op.expired && (c.task_id.is_none() || op.task_id == c.task_id))
                .map(|op| op.id)
                .ok_or_else(|| ToolError::new(ToolErrorKind::NotFound, "no undoable edit operation in this task"))?
        }
    };
    super::undo(c, id)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ctx, run};
    use super::*;

    #[test]
    fn undo_last_edit_reverts_latest_operation_in_task() {
        let c = ctx(&[("a.txt", "before\n")]);
        run(&c, "replace_text", json!({ "path": "a.txt", "oldText": "before", "newText": "after" })).unwrap();
        assert_eq!(std::fs::read_to_string(c.root.join("a.txt")).unwrap(), "after\n");
        let u = run(&c, "undo_last_edit", json!({})).unwrap();
        assert_eq!(u["restored"], json!(["a.txt"]));
        assert_eq!(std::fs::read_to_string(c.root.join("a.txt")).unwrap(), "before\n");
        // List processes and ports succeed without error
        assert!(run(&c, "list_processes", json!({})).unwrap()["procs"].is_array());
        assert!(run(&c, "list_ports", json!({})).is_ok());
    }
}
