#!/usr/bin/env bash
set -uo pipefail
here=x11-check out=target/x11-check work=$(mktemp -d "$RUNNER_TEMP/keys.XXXXXX")
mkdir -p "$out"
missing=() failed=()
fetch() {
  mkdir -p "$work/$1" && cd "$work/$1" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 600 -o "$3" "https://github.com/ardia-browser/ardia/releases/download/$2/$3" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 60 -o "$3.sha256" "https://github.com/ardia-browser/ardia/releases/download/$2/$3.sha256" &&
    sha256sum -c "$3.sha256"
}
key=$(engine/engine-key.sh --platform linux)
(fetch app v0.2.53-nightly.5 Ardia-0.2.53-nightly.5-linux-x64.tar.xz) & a=$!
(fetch engine "engine-${key:0:12}" "ArdiaCore-${key:0:12}-linux-x64.tar.xz") & b=$!
if ! scripts/linux/apt-install.sh openbox xfwm4 metacity xdotool xclip x11-utils libxtst6 sway xwayland grim wtype ibus ibus-hangul; then missing+=("packages"); fi
wait $a || missing+=("the app package")
wait $b || missing+=("the engine")
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0

package() {
  local runtime=$work/built/ardia/lib/ardia core=$work/core/ardiacore-linux-x64 name
  FAST_CI=1 scripts/linux/build-gpui.sh app-lib --cpu x64 >"$out/build.out" 2>"$out/build.err" || { grep -E "^error" -A8 "$out/build.err" | head -60; return 1; }
  mkdir "$work/built" && tar -xJf "$work/app/"*.tar.xz -C "$work/built" &&
    python3 -I scripts/linux/runtime_files.py unpack --archive "$work/engine/"*.tar.xz --into "$work/core" --key "$key" >/dev/null || return 1
  cp "$runtime/chrome" "$work/shim"
  python3 -I scripts/linux/runtime_files.py list "$core" | while read -r name; do rm -rf "${runtime:?}/$name"; done
  python3 -I scripts/linux/runtime_files.py copy "$core" "$runtime" && mv -f "$runtime/chrome" "$runtime/ardia" || return 1
  if [ -f "$runtime/chrome_sandbox" ]; then mv -f "$runtime/chrome_sandbox" "$runtime/chrome-sandbox"; fi
  cp "$work/shim" "$runtime/chrome" && chmod 755 "$runtime/chrome" && cp --remove-destination "$(tail -1 "$out/build.out")" "$runtime/libardia_app.so" || return 1
  sha256sum "$runtime/libardia_app.so" "$(tail -1 "$out/build.out")"
}
built=0
if [ ${#missing[@]} = 0 ] && package; then built=1; echo "app built at $SECONDS s"; else missing+=("the built app"); fi

harness() { GPUI_CHECKS_HERE=1 scripts/gpui-checks.sh attached >"$out/$1.log" 2>&1; }
harness with-change; rc=$?
if [ $rc = 0 ] && grep -q "attached_linux: all checks passed" "$out/with-change.log"; then echo "PASS | X server test with the change"; else
  failed+=("X server test with the change"); echo "FAIL | X server test with the change, exit $rc"; grep -E "^error|panicked|assertion|^ *(left|right):" -A3 "$out/with-change.log" | tail -30
fi
cp -r "$here/before/." . && python3 -I "$here/unfixed-test.py" || missing+=("the unchanged source")
git diff --stat
harness without-change; rc=$?
if [ $rc != 0 ] && grep -q "keys with the page focused: false, the pointer at \[150" "$out/without-change.log"; then echo "PASS | X server test fails without the change, at the keyboard assertion:"; else
  missing+=("the keyboard assertion failing without the change"); echo "NOT PROVEN | exit $rc, but not at the keyboard assertion:"
fi
grep -E "^thread .main|^assertion|keys with the page|^ *(left|right):" -A2 "$out/without-change.log" | tail -14
echo "X server tests done at $SECONDS s"

probe() {
  local rc=0
  timeout -k 30 2400 node "$here/probe.mjs" "$work/built/ardia" "$out" changed "$1" "$2" >"$out/$1.txt" 2>&1 || rc=$?
  echo "$rc" >"$out/$1.rc"
}
if [ $built = 1 ]; then
  (probe openbox 2; probe metacity 1) & (probe xfwm4 1; probe none 1) & (probe xwayland 2) & wait
fi
for wm in openbox xfwm4 metacity none xwayland; do
  echo "=== $wm"
  cat "$out/$wm.txt" 2>/dev/null
  case $(cat "$out/$wm.rc" 2>/dev/null || echo none) in
    0) ;;
    1) failed+=("$wm") ;;
    *) missing+=("$wm") ;;
  esac
  grep -q "^TOTAL" "$out/$wm.txt" 2>/dev/null || missing+=("$wm total")
done
echo "RESULT after $SECONDS s: ${#failed[@]} failed (${failed[*]:-}), ${#missing[@]} did not run (${missing[*]:-})"
[ ${#missing[@]} = 0 ] || exit 2
[ ${#failed[@]} = 0 ] || exit 1
