#!/bin/bash
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out="$root/target/f6-prompt"
mkdir -p "$out"
sw_vers
clang++ -std=c++20 -fobjc-arc -O1 -Wall -o "$out/prompt" "$root/tools/tripwire/prompt.mm" -framework AppKit -framework Security || exit 1
echo "open before the test: $("$out/prompt" look | tr '\n' ' ')"
result=0
for turn in main-1 worker-1 main-2 worker-2; do
  mode=${turn%-*}
  "$out/prompt" "$mode" 12 > "$out/$turn.txt" 2>&1 &
  pid=$!
  sleep 8
  screencapture -x "$out/$turn.png"
  wait "$pid"
  status=$?
  echo "::: $turn"; cat "$out/$turn.txt"
  echo "$turn exit=$status"
  [ "$status" = 0 ] || result=1
  for _ in $(seq 1 20); do [ -z "$("$out/prompt" look)" ] && break; sleep 0.5; done
  left=$("$out/prompt" look | tr '\n' ' ')
  echo "$turn: prompt left after the test ended: ${left:-none}"
done
rm -f "$out/prompt"
exit "$result"
