"""Reads what bench/run.sh recorded and prints one line per run, then the
middle value (median) per side. Writes the same numbers to results.json.

Usage: python summarize.py <out folder> <runs>

Per "undo that" turn:
  written tokens  what the model wrote (output tokens), summed over its requests
  cost            what Claude Code says the turn cost (the session's cost so
                  far, less the cost of the task turn before it)
  seconds         wall time of the turn
  tool calls      how many tools the agent called
  exact           every file is byte for byte what it was before the task,
                  your own uncommitted edits included
"""
import json
import platform
import statistics
import sys
from pathlib import Path


def events(path):
    out = []
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            out.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return out


def left_different(path):
    """What the undo left different from before the task, as `diff` wrote
    it (lines with < were there before, lines with > are there now)."""
    if not path.exists():
        return ""
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    kept = lines[:60]
    if len(lines) > len(kept):
        kept.append(f"... and {len(lines) - len(kept)} more lines")
    return "\n".join(kept)


def result_of(items):
    for event in reversed(items):
        if event.get("type") == "result":
            return event
    return None


def tools_of(items):
    names = []
    for event in items:
        if event.get("type") != "assistant":
            continue
        for block in event.get("message", {}).get("content", []) or []:
            if isinstance(block, dict) and block.get("type") == "tool_use":
                names.append(block.get("name", "?"))
    return names


def sums(path):
    table = {}
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        # "<digest>  <name>", or "<digest> *<name>" where sha1sum reads in binary mode.
        parts = line.split(None, 1)
        if len(parts) == 2:
            table[parts[1].strip().lstrip("*")] = parts[0]
    if not table:
        raise SystemExit(f"{path} lists no files")
    return table


def differing(before, after):
    names = set(before) | set(after)
    return sorted(name for name in names if before.get(name) != after.get(name))


def main():
    out = Path(sys.argv[1])
    runs = int(sys.argv[2])
    rows = []
    for kind in ("undone", "plain"):
        for run in range(1, runs + 1):
            stem = f"{kind}-{run}"
            task_file = out / f"{stem}-task.jsonl"
            undo_file = out / f"{stem}-undo.jsonl"
            if not task_file.exists() or not undo_file.exists():
                continue
            task = result_of(events(task_file))
            undo_events = events(undo_file)
            undo = result_of(undo_events)
            if task is None or undo is None:
                print(f"{stem}: no result line, left out")
                continue
            before = sums(out / f"{stem}-0.sha")
            after_task = sums(out / f"{stem}-1.sha")
            after_undo = sums(out / f"{stem}-2.sha")
            tools = tools_of(undo_events)
            usage = undo.get("usage", {})
            cost = (undo.get("total_cost_usd") or 0.0) - (task.get("total_cost_usd") or 0.0)
            # A turn that did not continue the session reports its own cost.
            if cost <= 0:
                cost = undo.get("total_cost_usd") or 0.0
            rows.append(
                {
                    "side": kind,
                    "run": run,
                    "task_changed_files": len(differing(before, after_task)),
                    "written_tokens": usage.get("output_tokens", 0),
                    "cost_usd": round(cost, 4),
                    "seconds": round((undo.get("duration_ms") or 0) / 1000, 1),
                    "tool_calls": len(tools),
                    "tools": tools,
                    "not_put_back": differing(before, after_undo),
                    "left_different": left_different(out / f"{stem}-left.diff"),
                    "denied": [d.get("tool_name") for d in undo.get("permission_denials") or []],
                }
            )

    print(f"{'side':<8}{'run':>4}{'written tokens':>16}{'cost':>9}{'seconds':>9}{'tool calls':>12}  exact")
    for row in rows:
        left = row["not_put_back"]
        exact = "yes" if not left else "NO: " + ", ".join(left)
        print(
            f"{row['side']:<8}{row['run']:>4}{row['written_tokens']:>16}{row['cost_usd']:>9.4f}"
            f"{row['seconds']:>9.1f}{row['tool_calls']:>12}  {exact}"
        )
    summary = {}
    for kind in ("undone", "plain"):
        mine = [row for row in rows if row["side"] == kind]
        if not mine:
            continue
        summary[kind] = {
            "runs": len(mine),
            "written_tokens": statistics.median(row["written_tokens"] for row in mine),
            "cost_usd": round(statistics.median(row["cost_usd"] for row in mine), 4),
            "seconds": statistics.median(row["seconds"] for row in mine),
            "tool_calls": statistics.median(row["tool_calls"] for row in mine),
            "exact": sum(1 for row in mine if not row["not_put_back"]),
            "denied_tool_calls": sum(len(row["denied"]) for row in mine),
        }
        s = summary[kind]
        print(
            f"{kind:<8} median of {s['runs']}: {s['written_tokens']:.0f} written tokens, "
            f"${s['cost_usd']:.4f}, {s['seconds']:.1f} s, {s['tool_calls']:.0f} tool calls; "
            f"exact in {s['exact']} of {s['runs']}; denied tool calls: {s['denied_tool_calls']}"
        )

    def read(name):
        path = out / name
        return path.read_text(encoding="utf-8", errors="replace").strip() if path.exists() else ""

    record = {
        "claude_code": read("claude-version.txt"),
        "undone": read("undone-version.txt"),
        "model": read("model.txt"),
        "system": f"{platform.system()} {platform.release()}",
        "summary": summary,
        "runs": rows,
    }
    (out / "results.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    print(f"written: {out / 'results.json'}")


if __name__ == "__main__":
    main()
