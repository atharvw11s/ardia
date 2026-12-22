set -uo pipefail
os=$1; run=$2; export IO_V=0.2.53-nightly.5; mkdir -p io-out; src=$AGENT_DOWNLOADS/$run/engine-dev-$os-x64
if [ "$os" = win ]; then
  src=$(cygpath -u "$src"); ls "$src"; python -c "import shutil,sys;shutil.make_archive(r'C:\ioengine','zip',sys.argv[1])" "$(cygpath -w "$src")"
  printf none > scripts/io/url; echo "IO ##### before"; bash scripts/io-win.sh stock win_full.py; echo "IO before exit $?"; mv io-out/win.txt io-out/win-before.txt
  taskkill //F //IM Ardia.exe >/dev/null 2>&1; sleep 3; mv /c/io /c/io-before; sleep 1
  printf 'file:///C:/ioengine.zip' > scripts/io/url; echo "IO ##### after"; bash scripts/io-win.sh branch win_full.py; echo "IO after exit $?"; mv io-out/win.txt io-out/win-after.txt
else
  ls "$src"; python3 -c "import shutil,sys;shutil.make_archive('/tmp/ioengine','zip',sys.argv[1])" "$src"
  for e in stock branch; do for k in x11 sway; do
    mkdir -p /tmp/old/$e-$k; for d in $HOME/inputowner/app /tmp/ardia /tmp/eng; do [ -e $d ] && mv $d /tmp/old/$e-$k/; done
    printf 'file:///tmp/ioengine.zip' > scripts/io/url; echo "IO ##### $e $k"; bash scripts/io-after.sh full-$k $e; echo "IO $e $k exit $?"
  done; done
fi
exit 0
