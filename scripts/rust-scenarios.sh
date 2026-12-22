#!/usr/bin/env bash
#
# Walk scenarios 001-006 with the binaries from a folder instead of `uv run`.
#
# Usage: scripts/rust-scenarios.sh BINARY_FOLDER
#
# A stand-in for `uv` runs the given binaries, so scenarios/helper is used
# unchanged. Everything is written to a new temporary folder.

set -uo pipefail

BINARIES=$(cd "${1:?usage: rust-scenarios.sh BINARY_FOLDER}" && pwd)
HELPER=$(cd "$(dirname "$0")/../scenarios/helper" && pwd)
WORK=$(mktemp -d)
export HF_HOME=${HF_HOME:-$HOME/.cache/huggingface}
mkdir "$WORK/bin" "$WORK/home"
# shellcheck disable=SC2016
printf '#!/bin/sh\nshift\ntool=$1\nshift\nexec "%s/$tool" "$@"\n' "$BINARIES" > "$WORK/bin/uv"
chmod +x "$WORK/bin/uv"
export PATH="$WORK/bin:$PATH" HOME="$WORK/home"
FAILED=0
PID=
trap '[ -z "$PID" ] || "$HELPER/stop-server.sh" "$PID"' EXIT
cd "$WORK" || exit 1

check() { # NAME COMMAND...
  local name=$1
  shift
  if "$@" > /dev/null 2>&1; then echo "ok   $name"; else echo "FAIL $name"; FAILED=1; fi
}
# shellcheck disable=SC2329
absent() { ! grep -E "$1" "$2"; }
fetch() { curl -s -o "$1" -w '%{http_code}' "http://127.0.0.1:$PORT$2"; }

LEVELS='\b(INFO|DEBUG|WARNING|ERROR|CRITICAL)\b\s+\['
export CONTENT_PATH="$WORK/notes"
"$HELPER/setup-content-dir.sh" "$CONTENT_PATH" > /dev/null

"$HELPER/probe-mcp.sh" 001.out 001.err
check "001 first line is JSON" jq -e .result.serverInfo <(head -1 001.out)
check "001 only JSON on stdout" absent '^[^{]' 001.out
check "001 log lines on stderr" grep -E '\b(INFO|DEBUG|WARNING|ERROR)\b' 001.err

uv run semantic-search search kubernetes > 003.out 2> 003.err
check "003 exit code 0" test $? -eq 0
check "003 prints a note" grep -E '\.md(\s|:|$)' 003.out
check "003 no log lines on stdout" absent "$LEVELS" 003.out

export PORT=${PORT:-18331} LOG_FILE="$WORK/server.log"
PID=$("$HELPER/start-http-server.sh")
check "002 status 200" test "$(fetch 002.json '/search?q=kubernetes&top_k=3&scope=scenario')" = 200
check "002 up to 3 results" jq -e '.results | length > 0 and length <= 3' 002.json
check "002 path and score" jq -e 'all(.results[]; has("path") and has("score"))' 002.json
check "002 log names the port" grep "$PORT" "$LOG_FILE"
NOTE="/content?scope=scenario&path=$CONTENT_PATH"
fetch full.json "$NOTE/kubernetes.md" > /dev/null
fetch snippet.json "$NOTE/kubernetes.md&snippet=true&query=autoscaling&context_lines=0" > /dev/null
check "004 full" jq -e \
  '.path and .mode == "full" and (.content | contains("Kubernetes deployment notes"))' full.json
check "004 snippet" jq -e '.mode == "snippet" and (.content | contains("autoscaling"))' snippet.json
check "004 snippet is shorter" jq -es '(.[0].content | length) < (.[1].content | length)' \
  snippet.json full.json
check "004 log names the route" grep /content "$LOG_FILE"
check "005 outside: 400" test "$(fetch 005a.json '/content?path=/etc/passwd&scope=scenario')" = 400
check "005 outside: code" jq -e '.error.code == "PATH_OUTSIDE_ROOTS"' 005a.json
check "005 missing: 404" test "$(fetch 005b.json "$NOTE/does-not-exist.md")" = 404
check "005 missing: code" jq -e '.error.code == "FILE_NOT_FOUND"' 005b.json
"$HELPER/stop-server.sh" "$PID"

mkdir "$WORK/many"
for i in $(seq 1 1500); do
  printf '# Note %d\n\nContent for scenario 006 reindex concurrency.\n' "$i" > "$WORK/many/note-$i.md"
done
export CONTENT_PATH="$WORK/many" LOG_FILE="$WORK/006.log"
PID=$("$HELPER/start-http-server.sh")
fetch first.json /reindex > first.status &
FIRST=$!
for _ in $(seq 1 600); do
  grep -q "Manual reindex requested" "$LOG_FILE" && break
  sleep 0.1
done
check "006 second: 409" test "$(fetch second.json /reindex)" = 409
check "006 second: code" jq -e '.error.code == "REINDEX_IN_PROGRESS"' second.json
wait "$FIRST"
check "006 first: 200" test "$(cat first.status)" = 200
check "006 first: status ok" jq -e '.status == "ok"' first.json
check "006 rebuilt once" test "$(grep -c 'Manual reindex requested' "$LOG_FILE")" = 1
check "006 log names the route" grep /reindex "$LOG_FILE"

echo "failed=$FAILED work=$WORK"
exit "$FAILED"
