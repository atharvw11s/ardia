set -uo pipefail
bad=0; kit=$HOME/kit; mkdir -p "$kit"; cp run-kit/off.py "$kit/"
crates=(-p ardia-app -p ardia-ui -p ardia-state)
echo "=== CLIPPY"
cargo clippy --locked --no-deps --keep-going "${crates[@]}" --all-targets -- -D warnings > /tmp/c.log 2>&1 || bad=1
echo "clippy bad=$bad"; grep -aE -A14 '^(error|warning)' /tmp/c.log | head -200
echo "=== TESTS"
suites=(--lib --test integration)
for file in crates/ardia-state/tests/*.rs; do suites+=(--test "$(basename "$file" .rs)"); done
tests=0
cargo test --locked --no-fail-fast "${crates[@]}" "${suites[@]}" > /tmp/t.log 2>&1 || { tests=1; bad=1; }
echo "tests bad=$tests"; grep -aE '^ +Running|^test .*FAILED|panicked at|^ *(left|right):|^test result|^error' -A2 /tmp/t.log | head -200
part=(--lib -- shared_host tab_icons_follow pins:: tile_glyph the_ring)
echo "=== THE SAME PART, EVERYTHING ON"
cargo test --locked --no-fail-fast "${crates[@]}" "${part[@]}" > /tmp/p.log 2>&1 || bad=1
grep -aE '^test result|^test .*FAILED|^error' /tmp/p.log
for off in "a guess counts as the row's own icon" "the pin takes any page's icon" "the tile ignores the other app"; do
  echo "=== SWITCHED OFF: $off (failures wanted)"
  python3 "$kit/off.py" "$off" || { bad=1; continue; }
  cargo test --locked --no-fail-fast "${crates[@]}" "${part[@]}" > /tmp/m.log 2>&1
  grep -aE '^test .*FAILED|^test result: FAILED|^error' /tmp/m.log
  grep -qaE '^test .*FAILED' /tmp/m.log || { echo "NOTHING FAILED"; bad=1; }
  git checkout -q -- crates
done
echo "=== PICTURES"
code=$bad
bash run-kit/shared-host-pictures/run.sh || { bad=1; echo "PICTURES FAILED"; }
echo "RESULT bad=$bad (before the pictures: $code)"; exit $bad
