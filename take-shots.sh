set -uo pipefail
export ARDIA_SHOTS=$PWD/target/warning ARDIA_SHOT_ONLY=downloads-warning; mkdir -p "$ARDIA_SHOTS"
sudo apt-get install -y -q xvfb xauth fonts-dejavu-core >/dev/null 2>&1
shoot() { ARDIA_SHOT_LABEL=$1 xvfb-run -a -s "-screen 0 1280x1024x24" cargo test -p ardia-ui --test shots 2>&1 | grep -E "^error|panicked|Finished" | head; }
shoot after; cargo test -p ardia-state 2>&1 | grep -E "^test result|FAILED|panicked|^error" | head -20; echo "state=${PIPESTATUS[0]}"
cargo fmt -p ardia-ui -p ardia-state -- --check >/dev/null; echo "fmt=$?"; scripts/gpui-checks.sh --touched clippy 2>&1 | tail -6; echo "clippy=${PIPESTATUS[0]}"
git apply -R dl-fix.patch && shoot before; ls "$ARDIA_SHOTS"; exit 0
