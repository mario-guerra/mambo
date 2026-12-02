#!/usr/bin/env python3
"""Apply the MAMBO Blue Note Cleanroom theme to delivered Archify HTML."""

from pathlib import Path
import sys

THEME = """<!-- MAMBO Blue Note Cleanroom theme: generated postprocess -->
<style id="mambo-blue-note-cleanroom-theme">
  :root {
    --mambo-obsidian: #0C0E11;
    --mambo-cream: #F4F1EA;
    --mambo-slate: #161A20;
    --mambo-steel: #262C36;
    --mambo-amber: #F59E0B;
    --mambo-emerald: #10B981;
    --mambo-vermilion: #E11D48;
  }
  html[data-preset="editorial"][data-theme="dark"] {
    --bg: var(--mambo-obsidian);
    --grid: var(--mambo-steel);
    --panel: rgba(22, 26, 32, 0.96);
    --panel-border: var(--mambo-steel);
    --lane-fill: rgba(22, 26, 32, 0.62);
    --lane-stroke: #39414D;
    --text: #F3F4F6;
    --text-muted: #AEB5BE;
    --text-dim: #6C7480;
    --text-faint: #8B949E;
    --mask: var(--mambo-slate);
    --frontend-fill: rgba(245, 158, 11, 0.12);
    --frontend-stroke: var(--mambo-amber);
    --backend-fill: rgba(16, 185, 129, 0.12);
    --backend-stroke: var(--mambo-emerald);
    --database-fill: rgba(139, 148, 158, 0.12);
    --database-stroke: #B8C0CA;
    --cloud-fill: rgba(245, 158, 11, 0.09);
    --cloud-stroke: #FFC224;
    --security-fill: rgba(225, 29, 72, 0.13);
    --security-stroke: var(--mambo-vermilion);
    --messagebus-fill: rgba(245, 158, 11, 0.11);
    --messagebus-stroke: var(--mambo-amber);
    --external-fill: rgba(139, 148, 158, 0.13);
    --external-stroke: #AAB3BE;
    --arrow: #8B949E;
    --arrow-emphasis: var(--mambo-amber);
    --toolbar-bg: rgba(12, 14, 17, 0.94);
    --toolbar-border: var(--mambo-steel);
    --toolbar-text: var(--mambo-cream);
    --toolbar-hover: var(--mambo-slate);
    --toolbar-menu-bg: var(--mambo-slate);
  }
  html[data-preset="editorial"][data-theme="light"] {
    --bg: var(--mambo-cream);
    --grid: #D8D2C6;
    --panel: rgba(250, 248, 243, 0.97);
    --panel-border: #BDB4A5;
    --lane-fill: rgba(228, 222, 211, 0.52);
    --lane-stroke: #AFA493;
    --text: #17191D;
    --text-muted: #565E68;
    --text-dim: #8B8A85;
    --text-faint: #73716B;
    --mask: #FAF8F3;
    --frontend-fill: rgba(245, 158, 11, 0.10);
    --frontend-stroke: #B86E00;
    --backend-fill: rgba(16, 185, 129, 0.10);
    --backend-stroke: #087F59;
    --database-fill: rgba(87, 96, 107, 0.10);
    --database-stroke: #4B5563;
    --cloud-fill: rgba(245, 158, 11, 0.08);
    --cloud-stroke: #B86E00;
    --security-fill: rgba(225, 29, 72, 0.09);
    --security-stroke: #BE123C;
    --messagebus-fill: rgba(245, 158, 11, 0.10);
    --messagebus-stroke: #B86E00;
    --external-fill: rgba(87, 96, 107, 0.09);
    --external-stroke: #4B5563;
    --arrow: #6B7280;
    --arrow-emphasis: #A86400;
    --toolbar-bg: rgba(250, 248, 243, 0.96);
    --toolbar-border: #BDB4A5;
    --toolbar-text: #17191D;
    --toolbar-hover: #FFFFFF;
    --toolbar-menu-bg: #FAF8F3;
  }
  html[data-preset="editorial"] body {
    font-family: Inter, "Helvetica Neue", Arial, sans-serif;
    background-image: linear-gradient(rgba(38, 44, 54, 0.16) 1px, transparent 1px), linear-gradient(90deg, rgba(38, 44, 54, 0.16) 1px, transparent 1px);
    background-size: 80px 80px;
  }
  html[data-preset="editorial"] body::after {
    content: "";
    position: fixed;
    inset: 0;
    pointer-events: none;
    opacity: 0.028;
    z-index: 100;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='180' height='180'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.85' numOctaves='3' stitchTiles='stitch'/%3E%3C/filter%3E%3Crect width='180' height='180' filter='url(%23n)'/%3E%3C/svg%3E");
  }
  html[data-preset="editorial"] h1,
  html[data-preset="editorial"] .card h3 {
    font-family: "Space Grotesk", "Avenir Next", "Helvetica Neue", Arial, sans-serif;
    font-weight: 700;
    letter-spacing: -0.04em;
  }
  html[data-preset="editorial"] .diagram-container,
  html[data-preset="editorial"] .card {
    border-radius: 0;
    box-shadow: none;
  }
  html[data-preset="editorial"] .card:nth-child(2) { transform: rotate(-0.35deg); }
  html[data-preset="editorial"] .card:nth-child(3) { transform: rotate(0.25deg); }
  html[data-preset="editorial"] .header-row::after {
    color: var(--mambo-amber);
    border-bottom-color: var(--mambo-amber);
    font-family: "JetBrains Mono", monospace;
    font-style: normal;
  }
</style>"""

for name in sys.argv[1:]:
    path = Path(name)
    html = path.read_text()
    start = html.find('<!-- MAMBO Blue Note Cleanroom theme: generated postprocess -->')
    if start >= 0:
        end = html.find('</style>', start) + len('</style>')
        html = html[:start] + html[end:]
    html = html.replace(
        'data-preset-badge-editorial="EDITORIAL / FIELD NOTE"',
        'data-preset-badge-editorial="MAMBO / BLUE NOTE"',
    ).replace(
        'data-preset-badge-editorial-plate="ARCHIFY / PLATE 04"',
        'data-preset-badge-editorial-plate="MAMBO / LOT MAP"',
    )
    if '</head>' not in html:
        raise SystemExit(f'{path}: missing </head>')
    path.write_text(html.replace('</head>', f'{THEME}\n</head>', 1))
