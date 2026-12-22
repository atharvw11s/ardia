#!/usr/bin/env bash
set -uo pipefail
here=x11-check out=target/x11-check work=$(mktemp -d "$RUNNER_TEMP/keys.XXXXXX")
mkdir -p "$out"
finish() { echo "VERDICT ${1:-INCOMPLETE} | ${2:-}"; exit 0; }
stop() { finish INCOMPLETE "stopped at $1"; }
fetch() {
  mkdir -p "$work/$1" && cd "$work/$1" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 600 -o "$3" "https://github.com/ardia-browser/ardia/releases/download/$2/$3" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 60 -o "$3.sha256" "https://github.com/ardia-browser/ardia/releases/download/$2/$3.sha256" &&
    sha256sum -c "$3.sha256"
}
key=$(engine/engine-key.sh --platform linux)
(fetch app v0.2.53-nightly.5 Ardia-0.2.53-nightly.5-linux-x64.tar.xz) & a=$!
(fetch engine "engine-${key:0:12}" "ArdiaCore-${key:0:12}-linux-x64.tar.xz") & b=$!
scripts/linux/apt-install.sh xclip x11-utils sway xwayland grim python3-xlib libxkbcommon-tools || stop "packages"
wait $a || stop "the app package"
wait $b || stop "the engine"
nproc; dpkg-query -W sway 'libwlroots*' xwayland 2>/dev/null
xkbcli compile-keymap --layout us | head -c 40 | grep -q xkb_keymap || stop "the keymap"
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
core=$work/core/ardiacore-linux-x64
python3 -I scripts/linux/runtime_files.py unpack --archive "$work/engine/"*.tar.xz --into "$work/core" --key "$key" >/dev/null || stop "unpacking the engine"

build() {
  local runtime=$work/$1/ardia/lib/ardia lib name
  FAST_CI=1 scripts/linux/build-gpui.sh app-lib --cpu x64 >"$work/$1.out" 2>"$work/$1.err" || { grep -E "^error" -A8 "$work/$1.err" | head -60; return 1; }
  lib=$(tail -1 "$work/$1.out")
  mkdir "$work/$1" && tar -xJf "$work/app/"*.tar.xz -C "$work/$1" || return 1
  cp "$runtime/chrome" "$work/shim"
  python3 -I scripts/linux/runtime_files.py list "$core" | while read -r name; do rm -rf "${runtime:?}/$name"; done
  python3 -I scripts/linux/runtime_files.py copy "$core" "$runtime" && mv -f "$runtime/chrome" "$runtime/ardia" || return 1
  if [ -f "$runtime/chrome_sandbox" ]; then mv -f "$runtime/chrome_sandbox" "$runtime/chrome-sandbox"; fi
  cp "$work/shim" "$runtime/chrome" && chmod 755 "$runtime/chrome" && cp --remove-destination "$lib" "$runtime/libardia_app.so" || return 1
  echo "$1 built at $SECONDS s: $(sha256sum <"$runtime/libardia_app.so" | cut -c1-16)"
}
build with || stop "the build with the change"
cp -r "$here/before/." . || stop "the unchanged source"
build without || stop "the build without the change"
cmp -s "$work/with/ardia/lib/ardia/libardia_app.so" "$work/without/ardia/lib/ardia/libardia_app.so" && stop "both builds are the same"
lanes=()
for lane in 1 2 3; do
  STARTS=40 LANE=$lane CHECK_SECONDS=2700 timeout -k 30 3000 node "$here/xwayland.mjs" "$work/with/ardia" "$work/without/ardia" "$out/$lane" 40 >"$out/$lane.txt" 2>&1 & lanes+=($!)
done
wait "${lanes[@]}"
echo "starts done at $SECONDS s"
for lane in 1 2 3; do echo "=== lane $lane"; cat "$out/$lane.txt"; done
node "$here/starts-verdict.mjs" "$out"
exit 0
