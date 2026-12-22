set -euo pipefail
npm install -g bun@1.4.5 >/dev/null 2>&1; git clone -q --depth 1 -b viewport-full-socket https://github.com/ardia-browser/plugins.git /tmp/plugins; cd /tmp/plugins/plugins/cli/ts; bun install --frozen-lockfile >/dev/null 2>&1; sh scripts/build.sh --out /tmp/newcli/ardia 2>&1 | tail -3; ls -la /tmp/newcli; cd "$OLDPWD"
export IO_CLI=/tmp/newcli/ardia; bash scripts/io-after.sh viewport stock; mv io-out io-cli
