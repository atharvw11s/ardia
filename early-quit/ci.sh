#!/bin/bash
set -u
W="$RUNNER_TEMP/eq"; mkdir -p "$W/zip" "$W/app"
curl -fsSL --retry 3 -o "$W/zip/a.zip" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.5/Ardia-0.2.53-nightly.5.zip" || exit 9
ditto -x -k "$W/zip/a.zip" "$W/app" || exit 9
sw_vers -productVersion; uname -m; sysctl -n hw.ncpu
WORK="$W/run" bash early-quit/early-quit.sh "$W/app/Ardia.app" nightly5 "${1:-80}" "${2:-4000}"
echo "== first crash report, if any"
f=$(ls -t "$HOME/Library/Logs/DiagnosticReports/"*rdia*.ips 2>/dev/null | head -1)
[ -n "$f" ] && python3 -I early-quit/stack.py "$f"
exit 0
