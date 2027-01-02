# agent-test — Nova Studio website benchmark

One canonical prompt (`prompt.txt`), six isolated runs, one comparison page.

## Folders

Each run gets a fresh folder and may only write inside it, so outputs never interfere:

| Folder | What runs | Notes |
|--------|-----------|-------|
| `runs/01-agy-only/` | `agy` headless, `--mode auto`, sandbox on | baseline |
| `runs/02-claude-only/` | `claude -p --permission-mode acceptEdits`, sandboxed Bash, stream-json in/out | baseline |
| `runs/03-codex-only/` | `codex exec --json -s workspace-write -c approval_policy="never"` | baseline |
| `runs/04-taskx-over-agy/` | same agy binary via runtime `agy/run` | Cortex harness |
| `runs/05-taskx-over-claude/` | same claude binary via runtime `claude/run` (Auto: `approveAll`, `allowTools: [Bash]`) | Cortex harness |
| `runs/06-taskx-over-codex/` | same codex binary via runtime `codex/run` (Auto: `autoApprove`) | Cortex harness |

Baseline flags mirror exactly what Cortex passes in Auto mode (`runtime/src/{claude_cli,agy_cli,codex_cli}.rs`),
so CLI-alone vs Cortex-over-CLI differ only in the harness, not in permission posture. No bypass flags on either side.
Each run folder keeps `raw.jsonl` (engine transcript), `stderr.txt`, and `meta.json` (timing, exit, page checks).

## Commands

```sh
node agent-test/run.mjs                 # all six runs, sequentially (~2.5 h wall budget per run)
node agent-test/run.mjs 05-taskx-over-claude   # redo one folder
node agent-test/report.mjs              # rebuild report/index.html from results.json
node agent-test/smoke.mjs               # daemon sanity check (no model calls)
```

Run artifacts (`runs/`, `.data/`, `results.json`, `report/index.html`) are gitignored; the scripts are not.
