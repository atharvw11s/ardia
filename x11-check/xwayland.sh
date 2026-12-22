#!/usr/bin/env bash
set -uo pipefail
here=x11-check out=target/x11-check work=$(mktemp -d "$RUNNER_TEMP/keys.XXXXXX")
mkdir -p "$out"
finish() {
  if [ -s "$out/verdict.txt" ]; then tail -n 1 "$out/verdict.txt"; else echo "VERDICT INCOMPLETE | control: NOT RUN | without: NOT RUN | with: NOT RUN | stopped at: $1"; fi
  exit 0
}
fetch() {
  mkdir -p "$work/$1" && cd "$work/$1" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 600 -o "$3" "https://github.com/ardia-browser/ardia/releases/download/$2/$3" &&
    curl -fsSL --retry 3 --connect-timeout 10 --max-time 60 -o "$3.sha256" "https://github.com/ardia-browser/ardia/releases/download/$2/$3.sha256" &&
    sha256sum -c "$3.sha256"
}
key=$(engine/engine-key.sh --platform linux)
(fetch app v0.2.53-nightly.5 Ardia-0.2.53-nightly.5-linux-x64.tar.xz) & a=$!
(fetch engine "engine-${key:0:12}" "ArdiaCore-${key:0:12}-linux-x64.tar.xz") & b=$!
scripts/linux/apt-install.sh sway xwayland grim xclip python3-xlib libxkbcommon-tools x11-utils || finish "packages"
wait $a || finish "the app package"
wait $b || finish "the engine"
dpkg-query -W sway 'libwlroots*' xwayland 2>/dev/null
xkbcli compile-keymap --layout us | head -c 40 | grep -q xkb_keymap || finish "the keymap"
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
build() {
  local runtime=$work/$1/ardia/lib/ardia lib name core=$work/core/ardiacore-linux-x64
  FAST_CI=1 scripts/linux/build-gpui.sh app-lib --cpu x64 >"$work/$1.out" 2>"$work/$1.err" || { grep -E "^error" -A8 "$work/$1.err" | head -60; return 1; }
  lib=$(tail -1 "$work/$1.out")
  if [ ! -d "$core" ]; then python3 -I scripts/linux/runtime_files.py unpack --archive "$work/engine/"*.tar.xz --into "$work/core" --key "$key" >/dev/null || return 1; fi
  mkdir "$work/$1" && tar -xJf "$work/app/"*.tar.xz -C "$work/$1" || return 1
  cp "$runtime/chrome" "$work/shim"
  python3 -I scripts/linux/runtime_files.py list "$core" | while read -r name; do rm -rf "${runtime:?}/$name"; done
  python3 -I scripts/linux/runtime_files.py copy "$core" "$runtime" && mv -f "$runtime/chrome" "$runtime/ardia" || return 1
  if [ -f "$runtime/chrome_sandbox" ]; then mv -f "$runtime/chrome_sandbox" "$runtime/chrome-sandbox"; fi
  cp "$work/shim" "$runtime/chrome" && chmod 755 "$runtime/chrome" && cp --remove-destination "$lib" "$runtime/libardia_app.so" || return 1
  echo "$1 built at $SECONDS s: $(sha256sum <"$runtime/libardia_app.so" | cut -c1-16)"
}
build with || finish "the build with the change"
cp -r "$here/before/." . && git diff --stat || finish "the unchanged source"
build without || finish "the build without the change"
cmp -s "$work/with/ardia/lib/ardia/libardia_app.so" "$work/without/ardia/lib/ardia/libardia_app.so" && finish "both builds are the same"
CHECK_SECONDS=3300 timeout -k 30 3600 node "$here/xwayland.mjs" "$work/with/ardia" "$work/without/ardia" "$out" 5
echo "checks ended with $? at $SECONDS s"
finish "the checks"
