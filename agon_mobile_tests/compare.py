"""Build a self-contained visual review from a single Maestro run."""

import argparse
from base64 import b64encode
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("platform", choices=["android", "ios"])
parser.add_argument("results", type=Path)
parser.add_argument("output", type=Path)
args = parser.parse_args()
width = {"android": 320, "ios": 402}[args.platform]
platform = {"android": "Android", "ios": "iOS"}[args.platform]
reference = Path(__file__).parent / "web"


def image(path, label):
    png = path.read_bytes()
    if not png.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError(f"Expected a PNG screenshot at {path}")
    data = b64encode(png).decode("ascii")
    return f'<figure><figcaption>{label}</figcaption><img alt="{label}" src="data:image/png;base64,{data}"></figure>'


html = f"""<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Agon · Web and {platform}</title>
<style>
body {{ margin: 32px auto; max-width: {width * 2 + 24}px; padding: 0 16px; color: #16171a; font: 16px system-ui }}
section {{ display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 24px; break-inside: avoid }}
figure {{ margin: 0 }}
figcaption {{ color: #2952d9; margin-bottom: 12px; font-weight: 600 }}
img {{ width: 100%; outline: 1px solid #ebe6dc }}
</style>
<h1>Agon · Web and {platform}</h1>
<p>Web references use the sample season at {width} CSS pixels. Native screenshots include system bars.
Dates and times come from the test device.</p>
"""
for screen in ("feed", "create", "profile"):
    matches = list(args.results.rglob(f"{screen}.png"))
    if len(matches) != 1:
        parser.error(f"Expected one {screen}.png in {args.results}, found {len(matches)}")
    html += f"<h2>{screen.title()}</h2><section>"
    html += image(reference / f"web-{screen}-{width}.png", f"Mobile web · {screen}")
    html += image(matches[0], f"{platform} · {screen}")
    html += "</section>"

args.output.write_text(html, encoding="utf-8")
