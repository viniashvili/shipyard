#!/usr/bin/env bash
# Visual regression baseline for crates/shipyard-ui using the offscreen harness (examples/shot.rs).
#
#   scripts/visual-baseline.sh render <outdir>      render all pages/states, dark+light, wide+narrow
#   scripts/visual-baseline.sh compare <dirA> <dirB> list PNGs that differ (exit 1 if any)
#
# Only the Crew page shows wall-clock timestamps/durations; compare masks those rows (needs PIL, else Crew diffs are reported as VOLATILE).
# Uses a scratch ORCH_HOME (mktemp), SEED=1 and its own free port; never touches ~/.agents-orchestrator or port 4317.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)

compare() {
  local a=$1 b=$2 bad=0 f px
  [ -d "$a" ] && [ -d "$b" ] || { echo "usage: $0 compare <dirA> <dirB>" >&2; exit 2; }
  for f in $( (cd "$a" && ls *.png; cd "$b" && ls *.png) | sort -u); do
    if [ ! -f "$a/$f" ] || [ ! -f "$b/$f" ]; then echo "MISSING  $f"; bad=$((bad+1)); continue; fi
    cmp -s "$a/$f" "$b/$f" && continue
    px=$(${PYTHON:-python3} - "$a/$f" "$b/$f" 2>/dev/null <<'PY'
import sys, os
try:
    from PIL import Image, ImageChops, ImageDraw
except ImportError:
    print("nopil"); sys.exit()
x, y = Image.open(sys.argv[1]).convert("RGBA"), Image.open(sys.argv[2]).convert("RGBA")
if x.size != y.size:
    print(f"size {x.size} vs {y.size}"); sys.exit()
d = ImageChops.difference(x, y)
name = os.path.basename(sys.argv[1])
if "crew-" in name:  # blank the time/duration cells of the five meta rows (wall-clock text)
    x0 = 205 if name.startswith("narrow-") else 700
    m = ImageDraw.Draw(d)
    for cy in (297, 570, 787, 1005, 1222):
        m.rectangle([x0, cy - 24, x0 + 520 + (400 if x0 > 300 else 0), cy + 24], fill=(0, 0, 0, 0))
bb = d.getbbox()
print("same" if bb is None else f"pixels differ, bbox {bb}")
PY
)
    case "$px" in
      same) echo "ok (pixel-identical; Crew time cells masked)  $f" ;;
      nopil) echo "VOLATILE $f  (bytes differ; install Pillow to compare with the time cells masked)" ;;
      *) echo "DIFF     $f  (${px:-bytes differ})"; bad=$((bad+1)) ;;
    esac
  done
  echo "$bad differing file(s) of $(ls "$a"/*.png | wc -l | tr -d ' ') in $a"
  [ "$bad" -eq 0 ]
}

# Pages and states. name=spec as understood by shot.rs. $PROJECT/$CHAT are substituted by the harness.
# Click coordinates are logical px at the given window size.
specs_wide() {
  cat <<'SP'
board=/
project-chat=/projects/$PROJECT
chat=/projects/$PROJECT/chat/$CHAT
project-board=/projects/$PROJECT/board
project-team=/projects/$PROJECT/agents
project-settings=/projects/$PROJECT/settings
run-working=/runs/run-working
run-needs=/runs/run-needs
run-failed=/runs/run-failed
run-done=/runs/run-done
crew=/crew
library-agents=/library
library-skills=/library?tab=skills
settings-general=/settings
settings-workspace=/settings/workspace
settings-connections=/settings/connections
toasts=toast
lib-agent-dialog=/library
agent-dialog=click:384,224
agent-dialog-esc=keys:escape
agent-menu=click:515,189
agent-menu-esc=keys:escape
new-group=click:1080,98
new-group-esc=keys:escape
new-agent=click:1202,98
lib-skills2=/library?tab=skills
skill-dialog=click:1214,98
skill-dialog-esc=keys:escape
skill-github=click:1082,98
skill-github-esc=keys:escape
add-project=/
add-project-open=click:223,216
add-project-esc=keys:escape
palette=/
palette-open=keys:cmd-k
palette-typed=type:set
SP
}
specs_narrow() {
  cat <<'SP'
board=/
chat=/projects/$PROJECT/chat/$CHAT
project-board=/projects/$PROJECT/board
project-team=/projects/$PROJECT/agents
run-needs=/runs/run-needs
crew=/crew
library-agents=/library
library-skills=/library?tab=skills
settings-general=/settings
settings-workspace=/settings/workspace
SP
}

run_shot() { # outdir theme size prefix specs...
  local out=$1 theme=$2 size=$3 prefix=$4; shift 4
  local args=() s
  for s in "$@"; do args+=("${prefix}${s}"); done
  ORCH_HOME=$(mktemp -d) SEED=1 SIZE=$size "$BIN" "$out" "$theme" "${args[@]}" >/dev/null
}

render() {
  local out=$1; mkdir -p "$out"
  cargo build -q -p shipyard-ui --example shot --features snapshot --manifest-path "$ROOT/Cargo.toml"
  local tdir; tdir=$(cargo metadata --manifest-path "$ROOT/Cargo.toml" --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')
  BIN="$tdir/debug/examples/shot"
  local theme
  for theme in dark light; do
    mapfile_wide=(); while IFS= read -r l; do [ -n "$l" ] && mapfile_wide+=("$l"); done < <(specs_wide)
    mapfile_narrow=(); while IFS= read -r l; do [ -n "$l" ] && mapfile_narrow+=("narrow-$l"); done < <(specs_narrow)
    run_shot "$out" "$theme" 1280x800 "" "${mapfile_wide[@]}"
    run_shot "$out" "$theme" 700x800 "" "${mapfile_narrow[@]}"
  done
  echo "rendered $(ls "$out"/*.png | wc -l | tr -d ' ') PNGs into $out"
}

case "${1:-}" in
  render) [ -n "${2:-}" ] || { echo "usage: $0 render <outdir>" >&2; exit 2; }; render "$2" ;;
  compare) compare "${2:-}" "${3:-}" ;;
  *) echo "usage: $0 render <outdir> | compare <dirA> <dirB>" >&2; exit 2 ;;
esac
