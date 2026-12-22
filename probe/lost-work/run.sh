#!/usr/bin/env bash
set -euo pipefail
what=$1; out=$2; shift 2
here="$(cd "$(dirname "$0")" && pwd)"; repo=$PWD; work=$(mktemp -d); mkdir -p "$out"
quiet() { "$@" > "$work/step.log" 2>&1 || { tail -40 "$work/step.log"; echo "NO RESULT  setting up the machine failed: $*"; exit 3; }; }
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
quiet sudo apt-get update -qq
quiet sudo -E apt-get install -y -qq --no-install-recommends xvfb xauth gdb dbus gnome-keyring libsecret-1-0 libvulkan1 mesa-vulkan-drivers libgl1-mesa-dri libegl1 \
  fonts-dejavu-core libnss3 libnspr4 libatk1.0-0t64 libatk-bridge2.0-0t64 libatspi2.0-0t64 libcups2t64 libdbus-1-3 libx11-6 libx11-xcb1 libxcb1 \
  libxcb-xinput0 libxcb-xkb1 libxcomposite1 libxcursor1 libxdamage1 libxext6 libxfixes3 libxi6 libxinerama1 libxrandr2 libxtst6 libxkbcommon0 \
  libxkbcommon-x11-0 libwayland-client0 libwayland-cursor0 libwayland-egl1 libfontconfig1 libfreetype6 libgbm1 libdrm2 libexpat1 libcairo2 \
  libpango-1.0-0 libudev1 libasound2t64 libglib2.0-0t64 libgtk-3-0t64
[ "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" = 0 ] || quiet sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
quiet sudo sysctl -w kernel.yama.ptrace_scope=0
case "$what" in
  nightly:*)
    version=${what#nightly:}; name="Ardia-$version-linux-x64.tar.xz"
    for file in "$name" "$name.sha256"; do quiet curl -fsSL --retry 3 -o "$work/$file" "https://github.com/ardia-browser/ardia/releases/download/v$version/$file"; done
    [ "$(cut -d' ' -f1 "$work/$name.sha256")" = "$(sha256sum "$work/$name" | cut -d' ' -f1)" ] || { echo "NO RESULT  $name doesn't match its published checksum"; exit 3; }
    app=(--package "$work/$name") ;;
  *) if [ -d "$what" ]; then app=(--app "$what"); else app=(--package "$what"); fi ;;
esac
status=0
XDG_DATA_HOME="$work/data" XDG_RUNTIME_DIR="$(mkdir -m 700 "$work/run" "$work/data"; echo "$work/run")" \
  scripts/linux/keyring-session node "$here/memory-saver.mjs" "${app[@]}" --repo "$repo" --out "$out" "$@" || status=$?
echo "== files kept in $out"; ls -R "$out" | head -40
exit $status
