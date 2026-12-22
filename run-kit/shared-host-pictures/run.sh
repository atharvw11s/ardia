set -uo pipefail
before=c1ce0e464d1522b29b4ae67742844bb66583f143
root=$PWD; kit=$HOME/kit; out=$root/target/icons/scenes; mine=$(git rev-parse HEAD); mkdir -p "$out" "$kit"; cp "$(cd "$(dirname "$0")" && pwd)"/* "$kit/"
packages="mesa-vulkan-drivers python3-pil tesseract-ocr tesseract-ocr-eng"
sudo apt-get install -y -q $packages >/dev/null 2>&1 || { sudo apt-get update -qq; sudo apt-get install -y -q $packages >/dev/null 2>&1; } || echo "PACKAGES FAILED"
bad=0
scenes() {
  python3 "$kit/wire.py" "$kit" || return 1
  ARDIA_SHOTS=$out/$1 ARDIA_SHOT_ONLY=shared-host-icons cargo test --locked -p ardia-ui --features gpui_platform/x11,gpui_platform/wayland --test shots > "/tmp/scenes-$1.log" 2>&1; local code=$?
  echo "scenes $1: exit $code, $(ls "$out/$1" 2>/dev/null | wc -l) pictures (24 wanted)"; grep -aE '^error|panicked' -A8 "/tmp/scenes-$1.log" | head -60
  git checkout -q -- crates; rm -f crates/ardia-ui/tests/shots/shared_host_icons.rs; return $code
}
scenes after || bad=1
git fetch -q --depth 1 origin $before 2>/dev/null || true
git checkout -q -f --detach $before || exit 1
scenes before || bad=1
git checkout -q -f --detach "$mine"
python3 "$kit/compare.py" "$out" || bad=1
python3 "$kit/judge.py" "$out" || bad=1
exit $bad
