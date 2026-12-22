set -euo pipefail
must_fail() { if "$@" > /tmp/r 2>&1; then tail -5 /tmp/r; echo "REVERT-DID-NOT-FAIL $*"; exit 9; fi; grep -E "^test .*FAILED|AssertionError|Assertion|test result" /tmp/r | head -4; echo "REVERT-FAILS $*"; }
drop() { python3 - "$1" "$2" "$3" <<'P'
import sys; p,a,b=sys.argv[1:]; s=open(p).read(); assert s.count(a)==1,(p,a); open(p,'w').write(s.replace(a,b))
P
}
case $1 in
rust)
  cargo test -p ardia-engine --lib 2>&1 | grep -E "^test .*(dialog|window_without)|test result|panicked|^error|FAILED"
  cargo test -p ardia-app --lib -- front_window engine_dialog shell:: coordinator::tests 2>&1 | grep -E "^test .*(front|dialog)|test result|panicked|^error|FAILED"
  f=crates/ardia-app/src/front_window.rs; cp $f /tmp/k; drop $f "            engine.app_window_closed(native);" "            let _ = (native, engine);"; must_fail cargo test -p ardia-app --lib engine_dialog; cp /tmp/k $f
  drop $f "        self.natives.remove(&window)" "        self.natives.get(&window).copied()"; must_fail cargo test -p ardia-app --lib front_window ;;
engine)
  sudo apt-get update -qq; sudo apt-get install -y -qq --no-install-recommends libglib2.0-dev libatk1.0-dev pkg-config >/dev/null 2>&1 || true
  cd engine/ardiacore-linux/tests; python3 -m unittest test_password_check test_wayland_host test_app_host test_app_host_shutdown test_password_field 2>&1 | tail -12
  drop ../src/ardia/linux/ac_linux_password_turn.h "      if (window != 0 && entry.window == window) {" "      if (false && entry.window == window) {"; must_fail python3 -m unittest test_password_check ;;
lib) mkdir -p io-out; scripts/linux/build-gpui.sh app-lib --native 2>&1 | tail -5; so=$(find target* ${CARGO_TARGET_DIR:-target} -name 'libardia_app_host.so' -size +5M 2>/dev/null | head -1); ls -la $so; strip -g -o /tmp/app.so $so; zstd -q -12 -T0 /tmp/app.so -o io-out/app.so.zst; ls -la io-out ;;
esac
