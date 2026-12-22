set -uo pipefail
export ARDIA_SHOTS=$PWD/target/pins FONTCONFIG_FILE= ARDIA_SHOT_ONLY=emoji-pins ARDIA_SHOT_LABEL=${1:-before}
unset FONTCONFIG_FILE; mkdir -p "$ARDIA_SHOTS"
sudo apt-get install -y -q xvfb xauth fonts-noto-color-emoji fonts-dejavu-core >/dev/null 2>&1
xvfb-run -a -s "-screen 0 1280x1024x24" cargo test -p ardia-ui --test shots 2>&1 | grep -E "^error|panicked|-->|Finished" | head -30
ls "$ARDIA_SHOTS" | wc -l; exit 0
