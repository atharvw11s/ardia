set -uo pipefail
export ARDIA_SHOTS=$PWD/target/pins FONTCONFIG_FILE= ARDIA_SHOT_ONLY=emoji-pins ARDIA_SHOT_LABEL=${1:-before}
unset FONTCONFIG_FILE; mkdir -p "$ARDIA_SHOTS"
sudo apt-get install -y -q xvfb xauth mesa-vulkan-drivers fonts-noto-color-emoji fonts-dejavu-core >/dev/null 2>&1
xvfb-run -a -s "-screen 0 1280x1024x24" cargo test -p ardia-ui --test shots 2>&1 | grep -E "^error|panicked|-->|Finished" | head -30
ls "$ARDIA_SHOTS" | wc -l
[ "${2:-}" = tests ] || exit 0
cargo fmt -p ardia-ui -- --check > /dev/null; echo "fmt=$?"
cargo test -p ardia-ui --lib 2>&1 | grep -E "^test result|FAILED|panicked|^error|^    tests::|^    sidebar" | head -40; echo "tests=${PIPESTATUS[0]}"
scripts/gpui-checks.sh --touched clippy 2>&1 | tail -15; echo "clippy=${PIPESTATUS[0]}"; exit 0
