#!/bin/bash
set -uo pipefail
out=$PWD/target/android-ci; mkdir -p "$out"
export JAVA_HOME="$JAVA_HOME_17_X64" PATH="$HOME/.cargo/bin:$PATH" CARGO_PROFILE_DEV_DEBUG=0
yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null 2>&1
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" "platforms;android-36" "platforms;android-37.0" "build-tools;37.0.0" >/dev/null &
scripts/mobile/build-android-core.sh --host-only > "$out/core.log" 2>&1 || { tail -30 "$out/core.log"; exit 1; }
wait
tests() {
  (cd apps/android && ./gradlew --console=plain --max-workers=4 -Pardia.core.abis=arm64-v8a -Pardia.core.prebuilt=true -PardiaBuildRoot="$RUNNER_TEMP/android" -x buildArdiaCore -x buildArdiaHostCore :app:testDebugUnitTest "$@") > "$out/gradle.log" 2>&1
  local rc=$?
  grep -E "^e: |FAILED|^BUILD|tests completed" "$out/gradle.log" | head -30
  python3 - "$RUNNER_TEMP/android" <<'P'
import glob, re, sys
t = f = 0
for p in glob.glob(sys.argv[1] + "/**/test-results/testDebugUnitTest/TEST-*.xml", recursive=True):
    s = open(p).read(); h = re.search(r"<testsuite [^>]*>", s)[0]
    g = lambda k: int(re.search(k + r'="(\d+)"', h)[1])
    t += g("tests"); f += g("failures") + g("errors")
    for name, message in re.findall(r'<testcase name="([^"]+)"[^>]*>\s*<failure message="([^"]*)"', s): print("  ", name, "->", message[:2500])
print(t, "tests", f, "failed")
P
  return $rc
}
echo "== with the fix"
tests; whole=$?
grep -q "^e: " "$out/gradle.log" && { echo "does not compile"; exit 0; }
field=apps/android/app/src/main/kotlin/com/ardia/android/ui/AddressField.kt
text=apps/android/app/src/main/kotlin/com/ardia/android/ui/AddressText.kt
cp "$field" "$RUNNER_TEMP/field.kt"; cp "$text" "$RUNNER_TEMP/text.kt"
missed=0
undo() {
  echo "== undo: $1"
  cp "$RUNNER_TEMP/field.kt" "$field"; cp "$RUNNER_TEMP/text.kt" "$text"
  sed -i -e "$3" "$2"
  cmp -s "$RUNNER_TEMP/field.kt" "$field" && cmp -s "$RUNNER_TEMP/text.kt" "$text" && { echo "undo changed nothing"; missed=1; }
  tests --tests '*AddressT*' && { echo "NOT CAUGHT: $1"; missed=1; }
}
undo "what screen readers get" "$field" '/editableText = AnnotatedString(address.typed)/d'
undo "the touches" "$field" '/pointerInput(actions)/d'
undo "the quick tap" "$field" "s/else !address.written || fieldHasIt$/else true/"
undo "a completion wider than the field" "$field" "s/val writingWouldScroll = .*/val writingWouldScroll = false/"
undo "the keys" "$field" '/onPreviewKeyEvent(actions::press)/d'
undo "waiting for the field before a key" "$field" 's/while (address.written \&\& !fieldHasIt) withFrameNanos { }//'
undo "the keyboard moving the cursor" "$text" 's/if (drawn.isNotEmpty() \&\& moved \&\& next.text == field.text) {/if (false) {/'
echo "whole suite exit $whole, missed $missed"
exit 0
