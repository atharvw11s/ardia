set -euo pipefail
engine=$1; here=$PWD/scripts/io; W=/c/io; mkdir -p $W/eng io-out
v=${IO_V:-0.2.53-nightly.4}; f=Ardia-$v-windows-x64-setup.exe; rel=https://github.com/ardia-browser/ardia/releases/download/v$v
if [ "$engine" != stock ]; then curl -fsS --retry 2 -o $W/e.zip "$(cat $here/url)"; echo "engine downloaded"; fi; rm -f $here/url
curl -fsSL --retry 3 -o $W/$f $rel/$f; test "$(sha256sum $W/$f | cut -d' ' -f1)" = "$(curl -fsSL $rel/$f.sha256 | grep -oE '[0-9a-f]{64}')"; echo "IO installer checked"
MSYS_NO_PATHCONV=1 $W/$f /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER '/DIR=C:\io\app' '/LOG=C:\io\setup.log' || { tail -20 $W/setup.log; exit 1; }
taskkill //F //IM Ardia.exe >/dev/null 2>&1 || true; x=$(dirname "$(find $W/app -name Ardia.exe | head -1)"); echo "IO app in $x"
if [ "$engine" != stock ]; then
  python -m zipfile -e "$(cygpath -w $W/e.zip)" "$(cygpath -w $W/eng)"; (cd $W/eng; sha256sum -c SHA256SUMS)
  mkdir -p $W/x; python -m zipfile -e "$(cygpath -w $W/eng/ardia-chromium-win-x64.zip)" "$(cygpath -w $W/x)"
  dll=$(find $W/x -name chrome.dll | head -1); test -n "$dll" || { echo "IO PROBLEM no chrome.dll in the engine"; exit 1; }; d=$(dirname "$dll"); old=$(sha256sum "$(find "$x" -name chrome.dll | head -1)" | cut -c1-12)
  (cd "$d"; n=0; m=""; while read -r p; do if [ -f "$x/$p" ]; then cp -f "$p" "$x/$p"; n=$((n+1)); else m="$m $p"; fi; done < <(find . -type f -printf '%P\n'); echo "IO engine $(cat $W/eng/engine-key) laid over $v: $n files; not in the app: $(echo $m | cut -c1-300)")
  new=$(sha256sum "$(find "$x" -name chrome.dll | head -1)" | cut -c1-12); echo "IO chrome.dll $old -> $new"; [ "$old" != "$new" ]
fi
python -m pip install -q psutil websocket-client pillow; python $here/${2:-win_held.py} "$(cygpath -w "$x")" 'C:\io\run' | tee io-out/win.txt; tail -c 60000 $W/run/ardia.log > io-out/ardia.log || true
