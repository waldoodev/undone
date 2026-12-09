"""Draws the benchmark's medians as a picture: one small bar chart per
measure, with Undone and without, in a light and a dark version.

Usage: python chart.py <results.json> <out prefix> [note for the last line, in place of the system]

Writes <out prefix>-light.svg and <out prefix>-dark.svg. Every number in the
picture is read from the results file; nothing is typed in by hand.
"""
import json
import sys
from pathlib import Path

WIDTH = 640
PAD = 24
BAR_X = 132
BAR_MAX = 370
BAR_H = 16
FONT = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif"

# The two bar colours were checked with the dataviz palette validator on
# each surface (colour-blind separation, contrast of 3:1 or more). Text is
# never in a bar's colour.
THEMES = {
    "light": {
        "surface": "#ffffff",
        "border": "#d9d9d9",
        "ink": "#191919",
        "soft": "#666666",
        "axis": "#c2c2c2",
        "undone": "#257de0",
        "plain": "#8a8a8a",
    },
    "dark": {
        "surface": "#0d1117",
        "border": "#30363d",
        "ink": "#efefef",
        "soft": "#9c9c9c",
        "axis": "#474747",
        "undone": "#338ced",
        "plain": "#868686",
    },
}

SIDES = (("undone", "With Undone"), ("plain", "Without"))


def number(value):
    return f"{value:,.0f}" if float(value).is_integer() else f"{value:,.1f}"


MEASURES = (
    ("written_tokens", "Tokens the model wrote", number, "fewer"),
    ("cost_usd", "Cost", lambda v: f"${v:.3f}", "cheaper"),
    ("seconds", "Time", lambda v: f"{v:.1f} s", "faster"),
    ("tool_calls", "Tool calls", number, "fewer"),
)


def bar(x, y, width, height, color):
    """A bar that is square at its start and rounded at its end."""
    r = min(4, width / 2, height / 2)
    return (
        f'<path d="M{x},{y} h{width - r:.1f} a{r},{r} 0 0 1 {r},{r} v{height - 2 * r:.1f} '
        f'a{r},{r} 0 0 1 -{r},{r} h-{width - r:.1f} z" fill="{color}"/>'
    )


def text(x, y, words, color, size=12.5, weight=400, anchor="start"):
    words = words.replace("&", "&amp;").replace("<", "&lt;")
    return (
        f'<text x="{x}" y="{y}" fill="{color}" font-size="{size}" font-weight="{weight}" '
        f'text-anchor="{anchor}">{words}</text>'
    )


def draw(results, theme, note):
    summary = results["summary"]
    runs = results["runs"]
    rounds = summary["undone"]["runs"]
    model = results.get("model", "").capitalize()
    parts = []
    y = PAD + 16
    parts.append(text(PAD, y, "Asked to undo its last task: what it took the agent", theme["ink"], 16, 600))
    y += 20
    parts.append(
        text(
            PAD,
            y,
            f"Claude Code with {model}. The middle value of {rounds} rounds per side. Shorter bars are better.",
            theme["soft"],
            12,
        )
    )
    y += 30

    for key, title, show, word in MEASURES:
        mine, other = summary["undone"][key], summary["plain"][key]
        parts.append(text(PAD, y, title, theme["ink"], 13, 600))
        if mine and other > mine:
            parts.append(text(WIDTH - PAD, y, f"{other / mine:.1f}× {word}", theme["soft"], 12, 400, "end"))
        y += 10
        top = y
        longest = max(mine, other) or 1
        for side, label in SIDES:
            value = summary[side][key]
            width = max(2, BAR_MAX * value / longest)
            parts.append(text(PAD, y + 12.5, label, theme["ink"]))
            parts.append(bar(BAR_X, y, width, BAR_H, theme[side]))
            parts.append(text(BAR_X + width + 8, y + 12.5, show(value), theme["ink"], 12.5, 600))
            y += BAR_H + 6
        parts.append(
            f'<line x1="{BAR_X}" y1="{top - 3}" x2="{BAR_X}" y2="{y - 3}" stroke="{theme["axis"]}" stroke-width="1"/>'
        )
        y += 22

    # Did everything come back? One dot per round: filled when every file
    # was byte for byte what it was before the task.
    parts.append(text(PAD, y, "Every file back exactly as it was", theme["ink"], 13, 600))
    y += 10
    for side, label in SIDES:
        parts.append(text(PAD, y + 12.5, label, theme["ink"]))
        mine = [row for row in runs if row["side"] == side]
        x = BAR_X + 8
        for row in mine:
            if row["not_put_back"]:
                parts.append(
                    f'<circle cx="{x}" cy="{y + 8}" r="5.25" fill="none" stroke="{theme[side]}" stroke-width="1.5"/>'
                )
            else:
                parts.append(f'<circle cx="{x}" cy="{y + 8}" r="6" fill="{theme[side]}"/>')
            x += 20
        exact = summary[side]["exact"]
        parts.append(text(x + 2, y + 12.5, f"{exact} of {len(mine)} rounds", theme["ink"], 12.5, 600))
        y += BAR_H + 6
    y += 18

    parts.append(f'<line x1="{PAD}" y1="{y - 10}" x2="{WIDTH - PAD}" y2="{y - 10}" stroke="{theme["border"]}"/>')
    y += 8
    foot = " · ".join(
        part
        for part in (
            "Claude Code " + results.get("claude_code", "").split(" ")[0],
            results.get("undone", "").replace("undone", "Undone"),
            note,
        )
        if part.strip()
    )
    parts.append(text(PAD, y, foot, theme["soft"], 11.5))
    y += 16
    parts.append(text(PAD, y, "How it was measured, and every round's numbers: bench/README.md", theme["soft"], 11.5))
    height = y + PAD - 6

    described = "; ".join(
        f"{title}: {show(summary['undone'][key])} with Undone, {show(summary['plain'][key])} without"
        for key, title, show, _ in MEASURES
    )
    return "\n".join(
        [
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}" '
            f'viewBox="0 0 {WIDTH} {height}" font-family="{FONT}" role="img">',
            f"<title>Undoing an AI agent's task, with Undone and without</title>",
            f"<desc>{described}.</desc>",
            f'<rect x="0.5" y="0.5" width="{WIDTH - 1}" height="{height - 1}" rx="8" '
            f'fill="{theme["surface"]}" stroke="{theme["border"]}"/>',
            *parts,
            "</svg>",
            "",
        ]
    )


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    results = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    note = sys.argv[3] if len(sys.argv) > 3 else results.get("system", "")
    for name, theme in THEMES.items():
        path = Path(f"{sys.argv[2]}-{name}.svg")
        path.write_text(draw(results, theme, note), encoding="utf-8")
        print(f"written: {path}")


if __name__ == "__main__":
    main()
