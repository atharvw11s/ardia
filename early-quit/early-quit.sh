#!/bin/bash
set -u
APP=$1; LABEL=$2; RUNS=${3:-60}; SPAN=${4:-2000}; WORK=${WORK:-$HOME/eqt}; HERE=$(cd "$(dirname "$0")" && pwd)
BIN="$APP/Contents/MacOS/Ardia"; S="$WORK/$LABEL"; rm -rf "$S"; mkdir -p "$S"
[ -x "$BIN" ] || { echo "no app at $APP"; exit 9; }
clang -fobjc-arc -framework AppKit -O1 -o "$WORK/eq" "$HERE/eq.m" || exit 9
mkdir -p "$S/www"; for n in one two three four; do echo "<!doctype html><title>$n</title>$n" > "$S/www/$n.html"; done
python3 -I -m http.server 8793 --bind 127.0.0.1 --directory "$S/www" > /dev/null 2>&1 & WEB=$!
trap 'kill $WEB 2>/dev/null' EXIT
U=http://127.0.0.1:8793
export ARDIA_TEST_TELEMETRY_ENDPOINT=http://127.0.0.1:9/x
[ -n "${HIDDEN:-}" ] && export ARDIA_BACKGROUND=1
fresh() { rm -rf "$S/D"; cp -R "$1" "$S/D"; }
pages() { python3 -I "$HERE/pages.py" "$1" 8793; }
mkdir "$S/seed0"
echo '{"version":2,"sharing":false,"installId":"99999999-2222-4333-8444-555555555555","decidedAt":1,"askDoneAt":1,"epoch":"q","crashCursor":1}' > "$S/seed0/telemetry.json"
export ARDIA_DATA_DIR="$S/seed0"
echo "seed: $("$WORK/eq" 15000 terminate 30 "$BIN" --no-onboarding "$U/one.html" "$U/two.html" "$U/three.html" 2> "$S/seed.log")"
echo "saved pages in the seed: $(pages "$S/seed0")"
find "$S/seed0" -maxdepth 1 | sed "s|$S/seed0||" | sort | tr '\n' ' '; echo
WANT=$(pages "$S/seed0"); export ARDIA_DATA_DIR="$S/D"; : > "$S/results.txt"
one() {
  fresh "$S/seed0"; local out; out=$("$WORK/eq" "$2" "$1" 30 "$BIN" --no-onboarding ${3:-} 2> "$S/last.log"); local got; got=$(pages "$S/D")
  local kept=changed; [ "$got" = "$WANT" ] && kept=kept
  local before=no; grep -q 'never finished starting' "$S/last.log" "$S/D/Logs/"* 2>/dev/null && before=yes
  echo "$1 $out $kept $before" >> "$S/results.txt"; [ "$kept" = changed ] && echo "  $1 at $2: pages are $got"
}
for i in $(seq 0 $((RUNS - 1))); do D=$((i * SPAN / RUNS)); one terminate $D; one sigterm $D; done
echo "== $LABEL: how asked, how it ended, saved pages, ended before the start was done"
awk '{print $1,$5,$6,$7,$8}' "$S/results.txt" | sort | uniq -c
echo "slowest quit: $(sort -k4 -n "$S/results.txt" | tail -1)"
one terminate 400 "$U/four.html"; one terminate 900 "$U/four.html"
echo "== a link starts Ardia, quit, then a normal start"; tail -2 "$S/results.txt"
echo "next start: $("$WORK/eq" 12000 terminate 30 "$BIN" --no-onboarding 2> "$S/next.log"); pages now: $(pages "$S/D")"
ls -t "$HOME/Library/Logs/DiagnosticReports" 2>/dev/null | grep -i '^ardia' | head -5
