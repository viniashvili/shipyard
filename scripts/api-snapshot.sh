#!/usr/bin/env bash
# Usage: scripts/api-snapshot.sh <shipyard-binary> <output-dir> [port]
# Starts a throwaway server (scratch ORCH_HOME), records normalised API responses, stops it.
set -u
BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); OUT=$2; PORT=${3:-4399}
[ "$PORT" = 4317 ] && { echo "refusing port 4317"; exit 1; }
if lsof -i :"$PORT" >/dev/null 2>&1; then echo "port $PORT busy, pass another"; exit 1; fi
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd); rm -f "$OUT"/*.json "$OUT"/status.txt
H=$(mktemp -d); REPO=$(mktemp -d); export ORCH_HOME=$H PORT
git -C "$REPO" init -q; git -C "$REPO" -c user.email=a@b -c user.name=t commit -q --allow-empty -m init
(cd "$REPO" && exec "$BIN" serve >"$H/serve.log" 2>&1) & PID=$!
trap 'kill $PID 2>/dev/null; wait $PID 2>/dev/null' EXIT
B=http://127.0.0.1:$PORT/api
for i in $(seq 60); do curl -sf $B/settings >/dev/null && break; sleep 0.5; done
J='content-type: application/json'
# Normalise: temp paths, ids (uuid/hex), timestamps; sort keys.
norm() { sed -e "s#$H#<HOME>#g" -e "s#$REPO#<REPO>#g" -e "s#/private<#<#g" -e "s#${PID_:-@@NONE@@}#<PID>#g" -e "s#$(basename "$REPO")#<NAME>#g" -e "s#/var/folders/[^\"/]*/[^\"/]*/T/[^\"/ ]*#<TMP>#g" \
  | jq -S 'walk(if type=="string" then
      (if test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T") then "<TS>" else . end)
      | gsub("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";"<UUID>")
     elif type=="number" and . > 1000000000 then "<NUM>" else . end)' 2>/dev/null; }
# hit NAME METHOD PATH [BODY]; saves body to NAME.json, "NAME METHOD PATH CODE" to status.txt
hit() { local n=$1 m=$2 p=$3 d=${4:-}; local f=$OUT/$n.json code
  if [ -n "$d" ]; then code=$(curl -s -o "$f.raw" -w '%{http_code}' -X "$m" -H "$J" -d "$d" "$B$p")
  else code=$(curl -s -o "$f.raw" -w '%{http_code}' -X "$m" "$B$p"); fi
  if jq -e . "$f.raw" >/dev/null 2>&1; then norm <"$f.raw" >"$f"; else sed -e "s#$H#<HOME>#g" -e "s#$REPO#<REPO>#g" "$f.raw" >"$f"; fi
  rm -f "$f.raw"; echo "$n $m $(echo "$p" | sed -e "s#$PID_#<PID>#g") $code" >>"$OUT/status.txt"; }

# setup
R=$(curl -s -X POST -H "$J" -d "{\"path\":\"$REPO\",\"initGit\":true}" $B/projects)
PID_=$(echo "$R" | jq -r '.id // .project.id // empty')
[ -z "$PID_" ] && { echo "could not register project: $R"; exit 1; }
echo "$R" | norm >"$OUT/00-add-project.json"
curl -s -X PUT -H "$J" -d '{"agent":{"name":"snap-agent","description":"snapshot agent","tools":["Read"],"prompt":"You are a snapshot test agent.","skills":[]},"layer":"global"}' $B/library/agents >/dev/null
curl -s -X POST -H "$J" -d '{"name":"snap-skill","description":"snapshot skill","body":"# Snap\nbody"}' $B/library/skills >/dev/null
curl -s -X POST -H "$J" -d '{"name":"proj-skill","description":"project skill","body":"# P\nbody"}' $B/projects/$PID_/skills/new >/dev/null
curl -s -X POST -H "$J" -d '{"name":"Snap Group"}' $B/library/groups >/dev/null

hit projects GET /projects
hit config GET /projects/$PID_/config
hit library-catalog GET /projects/$PID_/library/catalog
hit chats GET /projects/$PID_/chats
hit skills GET /projects/$PID_/skills
hit agent-skills GET /projects/$PID_/agent-skills
hit lessons GET /projects/$PID_/lessons
hit briefs GET /projects/$PID_/briefs
hit guides GET /projects/$PID_/guides
hit settings GET /settings
hit connections GET /connections
hit library GET "/library?project=$PID_"
hit library-global GET /library
hit groups GET /library/groups
hit lib-skills GET /library/skills
hit lib-skill GET /library/skills/snap-skill
hit agent-raw GET /library/agents/snap-agent/raw
hit runs GET /runs
hit runs-latest GET /runs/latest
hit runs-project GET "/runs?project=$PID_"
# mutations with deterministic results
hit put-config PATCH /projects/$PID_/config '{"models":{"lead":"haiku"}}'
hit config-after GET /projects/$PID_/config
hit lib-skill-update PUT /library/skills/snap-skill '{"description":"changed","body":"# Snap2"}'
hit hide-agent POST /library/agents/snap-agent/hide '{}'
hit export-claude POST /projects/$PID_/export-claude '{}'
hit skills-after GET /projects/$PID_/skills
# error cases
hit err-project-delete-404 DELETE /projects/nope
hit err-config-404 GET /projects/nope/config
hit err-skills-404 GET /projects/nope/skills
hit err-chats-404 GET /projects/nope/chats
hit err-run-404 GET /runs/nope
hit err-run-diff-404 GET /runs/nope/diff
hit err-lib-skill-404 GET /library/skills/nope-none
hit err-agent-raw-404 GET /library/agents/nope-none/raw
hit err-add-project-badbody POST /projects '{"nope":1}'
hit err-add-project-notjson POST /projects 'garbage'
hit err-add-project-badpath POST /projects '{"path":"/definitely/not/here"}'
hit err-lib-skill-badbody POST /library/skills '{"name":"","description":"x","body":"y"}'
hit err-agent-noprompt PUT /library/agents '{"agent":{"name":"x","prompt":""}}'
hit err-agent-baglayer PUT /library/agents '{"layer":"builtin","agent":{"name":"x","prompt":"y"}}'
hit err-run-badbody POST /runs '{}'
hit err-settings-badbody PUT /settings '"x"'
hit err-group-badbody POST /library/groups '{}'
hit err-unknown-route GET /nothing-here
echo "snapshot: $(ls "$OUT" | wc -l) files in $OUT"
