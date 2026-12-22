#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends xvfb openbox xdotool imagemagick patchelf gcc libegl1 libegl-mesa0 libgl1-mesa-dri libgles2 mesa-utils-bin mesa-utils >/dev/null
sudo apt-get remove -y -qq mesa-vulkan-drivers >/dev/null 2>&1 || true
pkill Xvfb; pkill openbox
rm -rf "$RUNNER_TEMP/nightly" "$RUNNER_TEMP/fixed"; mkdir -p "$here/out" "$here/shim" "$RUNNER_TEMP/nightly"
cp "$(readlink -f /usr/lib/x86_64-linux-gnu/libEGL.so.1)" "$here/shim/libEGL_real.so.1"
patchelf --set-soname libEGL_real.so.1 "$here/shim/libEGL_real.so.1"
gcc -shared -fPIC -O1 -Wall -Wl,--no-as-needed -Wl,-soname,libEGL.so.1 -Wl,-rpath,"$here/shim" -o "$here/shim/libEGL.so.1" "$here/egl_shim.c" -L"$here/shim" -l:libEGL_real.so.1 -ldl || exit 1
[ -f "$RUNNER_TEMP/ardia.tar.xz" ] || curl -sfL -o "$RUNNER_TEMP/ardia.tar.xz" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.5/Ardia-0.2.53-nightly.5-linux-x64.tar.xz"
echo "d2c8eefbc9131598909d1318bd2109e6b4a82da1e8ddb9c327402af12863b66c  $RUNNER_TEMP/ardia.tar.xz" | sha256sum -c -
tar -xJf "$RUNNER_TEMP/ardia.tar.xz" -C "$RUNNER_TEMP/nightly"
nightly=$(dirname "$(dirname "$(find "$RUNNER_TEMP/nightly" -path '*/bin/ardia' | head -1)")")
export DISPLAY=:97
Xvfb :97 -screen 0 1280x900x24 -nolisten tcp +extension GLX &
sleep 2; openbox & sleep 1
try() {
  local name=$1 app=$2 library=$3 home=$HOME/n/$1
  mkdir -p "$home/data"
  env HOME="$home" ARDIA_DATA_DIR="$home/data" XDG_SESSION_TYPE=x11 LD_LIBRARY_PATH="$library" RUST_LOG=info,zbus=warn,tracing=warn \
    "$app/bin/ardia" --no-onboarding --ozone-platform=x11 --password-store=basic --no-sandbox > "$here/out/$name.log" 2>&1 &
  local pid=$!
  sleep 25
  import -window root "$here/out/$name.png"
  if kill -0 $pid 2>/dev/null; then echo "$name: running after 25 s"; xdotool key ctrl+t; sleep 1; xdotool type "hello"; sleep 1; import -window root "$here/out/$name-typed.png"; kill $pid; else wait $pid; echo "$name: ended with $?"; fi
  sleep 3; pkill -f "$app/" || true
  grep -iE "adapter|texture instance|Too many|panicked|refused to start|shim|No GPU" "$here/out/$name.log" | cut -c1-260 | sort | uniq -c | sort -rn | head -14
}
if [ -z "${AFTER_BINS:-}" ]; then
  try nightly-normal "$nightly" ""
  try nightly-no-vertex-storage "$nightly" "$here/shim"
fi
if [ -n "${AFTER_BINS:-}" ]; then
  cp -a "$nightly" "$RUNNER_TEMP/fixed"
  tar --zstd -xf "$AFTER_BINS" -C "$RUNNER_TEMP/fixed/lib/ardia"
  try fixed-normal "$RUNNER_TEMP/fixed" ""
  try fixed-no-vertex-storage "$RUNNER_TEMP/fixed" "$here/shim"
fi
tar -C "$here" -czf "$here/out.tgz" out
