set -euo pipefail
what=$1; engine=$2; here=$PWD/scripts/io; R=$HOME/inputowner; mkdir -p $R/app/base $R/out io-out /tmp/eng
v=${IO_V:-0.2.53-nightly.4}; f=Ardia-$v-linux-x64.tar.xz; rel=https://github.com/ardia-browser/ardia/releases/download/v$v
if [ "$engine" != stock ]; then curl -fsS --retry 2 -o /tmp/e.zip "$(cat $here/url)" && echo "engine downloaded"; fi; rm -f $here/url
(curl -fsSL --retry 3 -o /tmp/$f $rel/$f && curl -fsSL $rel/$f.sha256 | awk '{print $1"  /tmp/'$f'"}' | sha256sum -c && tar -xJf /tmp/$f -C /tmp && mv /tmp/ardia/* $R/app/base/) & a=$!
(sudo apt-get update -qq && sudo apt-get install -y -qq --no-install-recommends mutter pipewire wireplumber gstreamer1.0-pipewire gstreamer1.0-tools gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly sway labwc wlr-randr openbox xvfb xdotool x11-utils imagemagick grim wtype wf-recorder gnome-keyring dbus at-spi2-core python3-gi gir1.2-atspi-2.0 libglib2.0-bin unzip xz-utils ffmpeg fonts-dejavu-core libnss3 libasound2t64 libxkbcommon0 >/tmp/apt.log 2>&1 || { tail -20 /tmp/apt.log; exit 1; }) & b=$!
wait $a; wait $b
if [ "$engine" != stock ]; then
  unzip -oq /tmp/e.zip -d /tmp/eng; cd /tmp/eng; t=$(ls ArdiaCore-*-linux-x64.tar.xz); sha256sum -c $t.sha256; mkdir x; tar -xJf $t -C x --strip-components=1; cd x
  L=$R/app/base/lib/ardia; n=0; miss=""
  while read -r p; do q=$p; [ "$p" = chrome ] && q=ardia; if [ -f "$L/$q" ]; then cp -f "$p" "$L/$q"; n=$((n+1)); else miss="$miss $p"; fi; done < <(find . -type f -printf '%P\n')
  echo "IO engine $(cat /tmp/eng/engine-key) laid over $v: $n files replaced; not in the app:$(echo $miss | tr ' ' '\n' | grep -v '\.info$' | head -20 | tr '\n' ' ')"; cd $OLDPWD; cd "$(dirname "$(dirname "$here")")"
fi
if [ "$what" = smoke ]; then
  mkdir /tmp/pk; cp -a $R/app/base /tmp/pk/ardia; tar -C /tmp/pk -I 'xz -0 -T0' -cf /tmp/Ardia-smoke-linux-x64.tar.xz ardia
  rc=0; scripts/linux/keyring-session timeout -k 30s 10m node scripts/linux/smoke-gpui.mjs --wayland --record --no-sandbox --package /tmp/Ardia-smoke-linux-x64.tar.xz --out io-out/smoke --expected-version $v || rc=$?
  cat io-out/smoke/smoke-gpui.md | head -80; rm -rf io-out/smoke/scratch-data; du -sh io-out; exit $rc
fi
if [ -s $here/lib-url ] && [ "$(cat $here/lib-url)" != none ]; then curl -fsS --retry 2 -o /tmp/l.zip "$(cat $here/lib-url)"; rm -f $here/lib-url; mkdir -p /tmp/lib; unzip -oq /tmp/l.zip -d /tmp/lib; for t in /tmp/lib/*.tgz; do [ -f "$t" ] && tar -xzf "$t" -C /tmp/lib; done; zstd -dqf "$(find /tmp/lib -name app.so.zst | head -1)" -o $R/app/base/lib/ardia/libardia_app.so; echo "IO app library replaced"; else echo "IO app library: the nightly's own"; fi
node -e 'import(process.cwd()+"/scripts/linux/smoke-gpui.mjs").then(m=>m.seedSession(process.argv[1]))' $R
cat > /tmp/one.sh <<'S'
printf ci | gnome-keyring-daemon --unlock --components=secrets >/dev/null; cd $1; shift; exec python3 "$@"
S
case $what in
  proto-all) for k in sway labwc mutter; do for o in 0 5; do echo "IO ===== $k, wl_compositor cap $o"; IO_MON=2560x1600 IO_OLD=$o dbus-run-session -- bash /tmp/one.sh $here proto.py $k $engine-$k-old$o | grep -a '^IO' || true; done; done ;;
  proto-*) dbus-run-session -- bash /tmp/one.sh $here proto.py ${what#proto-} $engine-$what | grep -a '^IO' ;;
  full-*) dbus-run-session -- bash /tmp/one.sh $here full.py ${what#full-} $engine-$what | grep -a '^IO' ;;
  held-*) dbus-run-session -- bash /tmp/one.sh $here held.py ${what#held-} $engine-$what | grep -a '^IO' ;;
  viewport) dbus-run-session -- bash /tmp/one.sh $here viewport.py ;;
  dialog-*) dbus-run-session -- bash /tmp/one.sh $here dialog.py ${what#dialog-} $engine-$what $3 ${4:-} | grep -a "^IO" ;;
  *) dbus-run-session -- bash /tmp/one.sh $here launch.py $engine-$what $what ;;
esac
for d in $R/out/*; do [ -d "$d" ] || continue; n=$(basename $d); cp $d/film.mp4 io-out/$n.mp4 2>/dev/null || true; for g in $d/*.png; do cp $g io-out/$n-$(basename $g) 2>/dev/null || true; done; if [ -f $d/steps.json ]; then cp $d/steps.json io-out/$n-steps.json; zstd -q -19 -T0 $d/ardia.log -o io-out/$n.log.zst; else tail -c 60000 $d/ardia.log > io-out/$n.log; fi; for g in mutter gst pipewire; do [ -f $d/$g.log ] && tail -c 6000 $d/$g.log > io-out/$n-$g.log; done; done; ls -la io-out
