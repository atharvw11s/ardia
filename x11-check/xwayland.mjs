import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { appendFileSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { COMMAND_BAR_MIN_POINTS, CONTROL_PROTOCOL, FIELD_BOX, FIELD_COLOR, PAGE_COLOR, RUN_MARKER, SOCKET_NAME, coveredPagePixels, encodePng, findPage, holdVirtualPointer, isTransientStartupTimeout, latestViewport, pagePressAway, parsePpm, resolveAppLayout, seedSession, statusReady, tryConnectUnix, watchProcessFamily } from "../scripts/linux/smoke-gpui.mjs";

const [withApp, withoutApp, out, rounds] = process.argv.slice(2);
const ROUNDS = Number(rounds);
const ended = Date.now() + Number(process.env.CHECK_SECONDS ?? 3600) * 1000;
const here = (name) => fileURLToPath(new URL(name, import.meta.url));
const css = (c) => `rgb(${c.join(",")})`;
const PAGE = `<!doctype html><title>Keyboard check</title><style>html,body{margin:0;height:100%;overflow:hidden;background:${css(PAGE_COLOR)}}div{position:fixed;left:${FIELD_BOX.x}px;top:${FIELD_BOX.y}px;width:${FIELD_BOX.width}px;height:${FIELD_BOX.height}px;background:${css(FIELD_COLOR)}}</style><div></div><script>
const report=(p)=>fetch("/event?"+new URLSearchParams(p),{cache:"no-store"}).catch(()=>{});
const layout=()=>report({type:"ready",width:innerWidth,height:innerHeight,scale:devicePixelRatio});
addEventListener("click",()=>report({type:"click"}));
addEventListener("keydown",(e)=>report({type:"key",key:e.key}),true);
addEventListener("load",()=>requestAnimationFrame(()=>requestAnimationFrame(layout)));addEventListener("resize",layout);
</script>`;
const CASES = [];
for (const bar of [true, false]) for (const at of ["C", "A", "outside"]) CASES.push({ id: `${bar ? "bar-open" : "bar-closed"}/pointer-${at}`, bar, at });
CASES.push(
  { id: "click-C-bar-open/pointer-C", bar: true, at: "C", into: "button1", rounds: 3 },
  { id: "click-C-find-open/pointer-C", find: true, at: "C", into: "button1", rounds: 3 },
  { id: "right-click-C-bar-open/pointer-C", bar: true, at: "C", into: "button3", rounds: 3 },
  { id: "right-click-C-bar-closed/pointer-C", at: "C", into: "button3", rounds: 3 },
  { id: "bar-open-return/pointer-C", bar: true, at: "C", back: true, rounds: 3 },
  { id: "three-returns/pointer-A", at: "A", trips: 3, rounds: 3 },
  { id: "three-returns/pointer-outside", at: "outside", trips: 3, rounds: 3 },
);
if (process.env.STARTS) CASES.splice(0, CASES.length, { id: `start-${process.env.LANE}`, at: "A", start: true, rounds: Number(process.env.STARTS) });
const roundsOf = (plan) => plan.rounds ?? ROUNDS;
const CONTROLS = ["inside", "outside"].map((at) => ({ id: `control/pointer-${at}`, at, control: true }));
const rows = [];

async function once(side, plan, round) {
  const row = { side, id: plan.id, round };
  rows.push(row);
  const file = join(out, `${side}-${plan.id.replace("/", "-")}-${round}`);
  const scratch = mkdtempSync(join(tmpdir(), "keys-"));
  const marker = randomUUID();
  const env = { ...process.env, XDG_SESSION_TYPE: "x11", GSETTINGS_BACKEND: "memory", LC_ALL: "C.UTF-8", RUST_LOG: "info", WLR_BACKENDS: "headless", WLR_RENDERER: "pixman", WLR_LIBINPUT_NO_DEVICES: "1", [RUN_MARKER]: marker };
  for (const n of ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "ARDIA_BACKGROUND", "XMODIFIERS"]) delete env[n];
  for (const [n, d] of Object.entries({ HOME: "home", XDG_RUNTIME_DIR: "run", XDG_CONFIG_HOME: "config", XDG_DATA_HOME: "share", XDG_CACHE_HOME: "cache", XDG_STATE_HOME: "state", ARDIA_DATA_DIR: "data" })) mkdirSync((env[n] = join(scratch, d)), { mode: 0o700 });
  const events = [];
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/event") events.push(Object.fromEntries(url.searchParams));
    res.writeHead(url.pathname === "/page" ? 200 : 204, { "Content-Type": "text/html", "Cache-Control": "no-store" });
    res.end(url.pathname === "/page" ? PAGE : undefined);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  let family = null;
  let client = null;
  let pointer = null;
  const begin = (name, command, args, { pipes = false, answers = false, cwd, env: own = env } = {}) => {
    const log = openSync(`${file}.${name}.log`, "a");
    const proc = spawn(command, args, { env: own, cwd, detached: true, stdio: pipes ? ["pipe", "pipe", log] : ["ignore", log, log, ...(answers ? ["pipe"] : [])] });
    closeSync(log);
    proc.on("error", (error) => (row.error ??= `${name} didn't start: ${error.message}`));
    if (!family && proc.pid) family = watchProcessFamily(proc.pid, { marker });
    return proc;
  };
  const wait = async (what, ms, probe) => {
    for (const end = Date.now() + ms; ; await sleep(50)) {
      const found = await probe();
      if (found) return found;
      if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    }
  };
  const helper = (name, args) => {
    const proc = begin(name, "python3", ["-I", here(`./${name}.py`), ...args], { pipes: true });
    const lines = [];
    let rest = "";
    proc.stdin.on("error", () => {});
    proc.stdout.on("data", (chunk) => {
      const parts = (rest + chunk).split("\n");
      rest = parts.pop();
      lines.push(...parts);
      if (name === "watch") appendFileSync(`${file}.focus.txt`, parts.map((line) => `${line}\n`).join(""));
    });
    return { proc, lines };
  };
  const tool = (c, a, input) => spawnSync(c, a, { env, input, encoding: "utf8", timeout: 10_000 });
  try {
    const dbus = begin("dbus", "dbus-daemon", ["--session", "--nofork", "--print-address=3"], { answers: true });
    let address = "";
    dbus.stdio[3].on("data", (c) => (address += c));
    env.DBUS_SESSION_BUS_ADDRESS = (await wait("dbus", 10_000, () => /^(.+)\n/.exec(address)))[1];
    const config = join(scratch, "sway.config");
    writeFileSync(config, 'output * mode 1280x1024 position 0 0 scale 1\nxwayland force\ndefault_border none\ndefault_floating_border none\nfocus_follows_mouse no\nfor_window [class=".*"] floating enable, resize set width 1200 px height 900 px, move position 0 0\n');
    begin("sway", "sway", ["-d", "-c", config]);
    const named = (pattern) => () => readdirSync(env.XDG_RUNTIME_DIR).find((n) => pattern.test(n));
    env.SWAYSOCK = join(env.XDG_RUNTIME_DIR, await wait("sway", 15_000, named(/^sway-ipc\..+\.sock$/)));
    env.WAYLAND_DISPLAY = await wait("its display", 10_000, named(/^wayland-\d+$/));
    pointer = await holdVirtualPointer({ runtimeDir: env.XDG_RUNTIME_DIR, name: env.WAYLAND_DISPLAY });
    const keyboard = helper("keyboard", []);
    await wait("the one keyboard", 10_000, () => keyboard.lines[0] === "ready");
    const key = async (chord) => {
      const seen = keyboard.lines.length;
      keyboard.proc.stdin.write(`${chord}\n`);
      await wait(`the keyboard to press ${chord}`, 5_000, () => keyboard.lines.length > seen);
    };
    const exported = join(scratch, "sway.env");
    tool("swaymsg", ["exec", `env > ${exported}`]);
    env.DISPLAY = (await wait("XWayland", 15_000, () => existsSync(exported) && /^DISPLAY=(.+)$/m.exec(readFileSync(exported, "utf8"))))[1];
    const seat = (...a) => tool("swaymsg", ["seat", "-", "cursor", ...a]);
    const move = ({ x, y }) => seat("set", String(x), String(y));
    const click = async (at, button = "button1") => {
      move(at);
      await sleep(150);
      seat("press", button);
      await sleep(50);
      seat("release", button);
    };
    const shot = () => {
      const path = join(scratch, "g.ppm");
      const taken = tool("grim", ["-t", "ppm", path]);
      if (taken.status !== 0) throw new Error(`grim: ${taken.stderr}`);
      return parsePpm(readFileSync(path));
    };
    const place = () => {
      const all = [];
      const walk = (node) => {
        if (node.window && node.visible) all.push({ ...node.rect, focused: node.focused });
        for (const child of [...(node.nodes ?? []), ...(node.floating_nodes ?? [])]) walk(child);
      };
      walk(JSON.parse(tool("swaymsg", ["-t", "get_tree", "-r"]).stdout));
      return all;
    };
    const OUTSIDE = { x: 1250, y: 980 };
    let watch = null;
    const mark = async (text) => {
      const seen = watch.lines.length;
      watch.proc.stdin.write(`${text}\n`);
      await wait("the watcher", 5_000, () => watch.lines.slice(seen).some((line) => line.includes(`---- ${text}`)));
    };
    const leave = async () => {
      move(OUTSIDE);
      await sleep(400);
      const windows = place();
      const image = shot();
      const at = ({ x, y }) => [0, 1, 2].map((c) => image.pixels[(y * image.width + x) * 3 + c]).join(",");
      row.outside = `windows ${JSON.stringify(windows)}, screen at the pointer ${at(OUTSIDE)}, 40 px beside it ${at({ x: OUTSIDE.x - 40, y: OUTSIDE.y })}, corner ${at({ x: 1279, y: 1023 })}`;
      if (!windows.length || windows.some((r) => OUTSIDE.x >= r.x && OUTSIDE.x < r.x + r.width && OUTSIDE.y >= r.y && OUTSIDE.y < r.y + r.height)) throw new Error(`no place outside: ${row.outside}`);
    };
    const letters = ["a", "b", "c"];
    if (plan.control) {
      watch = helper("watch", ["plain"]);
      await wait("the plain window", 10_000, () => watch.lines.length && place().length);
      await sleep(500);
      await click({ x: 300, y: 200 });
      await sleep(400);
      if (plan.at === "outside") await leave();
      await mark("letters");
      const from = watch.lines.length;
      for (const letter of letters) await key(letter);
      await sleep(500);
      await mark("end");
      const presses = watch.lines.slice(from).filter((line) => / KeyPress +D /.test(line)).length;
      const releases = watch.lines.slice(from).filter((line) => / KeyRelease +D /.test(line)).length;
      row.detail = `${presses} presses and ${releases} releases of 3`;
      row.ok = presses === 3 && releases === 3;
    } else {
      tool("gnome-keyring-daemon", ["--unlock", "--components=secrets"], randomBytes(16).toString("hex"));
      seedSession(env.ARDIA_DATA_DIR);
      writeFileSync(join(env.ARDIA_DATA_DIR, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
      const layout = resolveAppLayout(side === "with" ? withApp : withoutApp);
      const { WAYLAND_DISPLAY, SWAYSOCK, ...appEnv } = env;
      const trace = plan.start && helper("trace", []);
      const traced = async (ask) => {
        const seen = trace.lines.length;
        trace.proc.stdin.write(`${ask}\n`);
        await wait(`the trace to answer ${ask}`, 10_000, () => trace.lines.length > seen);
        return trace.lines.at(-1).slice(ask.length + 1);
      };
      if (trace) {
        await wait("the trace", 10_000, () => trace.lines.includes("ready"));
        await traced("launch");
      }
      const began = Date.now();
      begin("app", layout.launcher, ["--no-onboarding", "--ozone-platform=x11"], { cwd: layout.runtime, env: appEnv });
      client = await wait("the control socket", 90_000, () => tryConnectUnix(join(env.ARDIA_DATA_DIR, SOCKET_NAME)).catch(() => null));
      let id = 0;
      const call = (m, p = {}) => client.request((id += 1), m, p);
      const early = (m, p) => call(m, p).catch((e) => (isTransientStartupTimeout(e) ? null : Promise.reject(e)));
      await wait("hello", 30_000, () => early("hello", { protocol: CONTROL_PROTOCOL }));
      await wait("a window", 30_000, async () => statusReady(await early("status")));
      await call("new_tab", { url: `http://127.0.0.1:${server.address().port}/page` });
      let looked = "";
      const opened = Date.now();
      const onScreen = () => {
        const v = latestViewport(events.filter((e) => e.type === "ready"));
        const f = v && findPage(shot(), v);
        looked = f ? `${JSON.stringify(v)}: ${f.why}` : "C never reported its size";
        return f?.ok && f;
      };
      const waiting = wait("window C on screen", 40_000, onScreen);
      if (plan.start) {
        const shown = await waiting.catch(() => null);
        row.launch = shown && Date.now() - began;
        row.tab = shown && Date.now() - opened;
        row.ok = Boolean(shown);
        row.missed = !shown;
        row.order = await traced("order").catch((e) => `no order: ${e.message}`);
        row.detail = shown ? `C on screen ${row.launch} ms after the launch, ${row.tab} ms after its tab opened` : `C not on screen after ${Date.now() - opened} ms: ${looked}`;
        if (!shown) {
          appendFileSync(join(out, "..", `misses-${side}`), `${plan.id} ${round}\n`);
          const swayTree = () => {
            const all = [];
            const walk = (node) => {
              if (node.window) all.push({ id: `0x${node.window.toString(16)}`, class: node.window_properties?.class, visible: node.visible, focused: node.focused, rect: node.rect, geometry: node.geometry });
              for (const child of [...(node.nodes ?? []), ...(node.floating_nodes ?? [])]) walk(child);
            };
            walk(JSON.parse(tool("swaymsg", ["-t", "get_tree", "-r"]).stdout));
            return JSON.stringify(all);
          };
          const facts = (row.facts = []);
          const learn = async (name, ask) => facts.push(`${name}: ${await Promise.resolve().then(ask).catch((e) => `unknown, ${e.message}`)}`);
          await learn("steps", () => traced("all"));
          await learn("state", () => traced("state"));
          await learn("sway lists", swayTree);
          await learn("status", async () => JSON.stringify(await call("status")).slice(0, 600));
          facts.push(`reports from C: ${JSON.stringify(events).slice(0, 600)}`);
          writeFileSync(`${file}.miss.png`, encodePng(shot()));
          const later = Date.now();
          const late = await wait("C later", 60_000, onScreen).catch(() => null);
          facts.push(late ? `C appeared by itself ${Date.now() - later} ms later` : `C still isn't on screen 60 s later: ${looked}`);
          if (!late) {
            for (const at of [{ x: 700, y: 500 }, { x: 760, y: 560 }]) {
              move(at);
              await sleep(300);
            }
            const moved = await wait("C after the pointer moved", 5_000, onScreen).catch(() => null);
            facts.push(moved ? "C appeared once the pointer moved over it" : `the pointer moving over it didn't bring C: ${looked}`);
          }
          await learn("state at the end", () => traced("state"));
          writeFileSync(`${file}.miss-end.png`, encodePng(shot()));
          for (const entry of readdirSync(env.ARDIA_DATA_DIR, { recursive: true, withFileTypes: true })) {
            if (entry.isFile() && /\.log$|chrome_debug/.test(entry.name)) facts.push(`${entry.name}: ${readFileSync(join(entry.parentPath, entry.name), "utf8").trimEnd().split("\n").slice(-40).join(" // ").slice(0, 6000)}`);
          }
          writeFileSync(`${file}.miss.txt`, `${facts.join("\n")}\n`);
        }
        return finish();
      }
      const { page } = await waiting;
      await sleep(700);
      watch = helper("watch", ["app"]);
      await wait("the watcher to find the windows", 10_000, () => watch.lines.some((line) => /watching .*A.*C/.test(line)));
      const over = { C: pagePressAway(page), A: { x: page.x - 96, y: page.y + page.height - 200 } };
      await mark("click on C");
      await click(over.C);
      await wait("the click", 8_000, () => events.some((e) => e.type === "click"));
      await sleep(500);
      await mark(`pointer to ${plan.at}`);
      if (plan.at === "outside") await leave();
      else move(over[plan.at]);
      await sleep(500);
      const covered = () => coveredPagePixels(shot(), page);
      const barOpen = () => covered() >= (plan.find ? 3_000 : COMMAND_BAR_MIN_POINTS);
      if (plan.bar || plan.find) {
        await mark("open the bar");
        await key(plan.find ? "ctrl+f" : "ctrl+l");
        await wait("the bar to open", 5_000, barOpen);
        await sleep(500);
      }
      const heard = () => events.filter((e) => e.type === "key" && !["Control", "Shift"].includes(e.key)).map((e) => e.key);
      const travel = async (trips, after) => {
        const switcher = helper("switch", []);
        await wait("the other window", 10_000, () => switcher.lines.includes("ready"));
        for (let n = 1; n <= trips; n += 1) {
          for (const to of ["away", "back"]) {
            await mark(`trip ${n} ${to}`);
            const from = switcher.lines.length;
            switcher.proc.stdin.write(`${to}\n`);
            await wait(`the switch ${to}`, 8_000, () => switcher.lines.length > from);
            if (switcher.lines.at(-1) !== "done") throw new Error(`trip ${n}: ${switcher.lines.at(-1)}`);
            await sleep(700);
          }
          await after?.();
        }
      };
      if (plan.back) await travel(1);
      if (plan.into || plan.trips) {
        const got = [];
        const type = async () => {
          await mark("letters");
          const from = heard().length;
          for (const letter of letters) await key(letter);
          await sleep(700);
          got.push(heard().slice(from).join(""));
        };
        let seen = "";
        if (plan.into) {
          await mark(`${plan.into} on C`);
          await click(over.C, plan.into);
          if (plan.into === "button3") {
            await sleep(800);
            seen = `, ${covered()} px covered after the right click`;
            await mark("Escape");
            await key("Escape");
          }
          await sleep(500);
          seen += `, ${covered()} px covered before typing`;
          await type();
        } else {
          await travel(plan.trips, type);
        }
        writeFileSync(`${file}.png`, encodePng(shot()));
        await mark("end");
        row.detail = `C had ${got.map((text) => `${text.length} of 3 keys`).join(", ")}${seen}`;
        row.ok = got.every((text) => text === "abc");
      } else {
      const before = heard().length;
      await mark("letters");
      for (const letter of letters) await key(letter);
      await sleep(800);
      const atC = heard().slice(before);
      writeFileSync(`${file}.png`, encodePng(shot()));
      let kept = "";
      if (plan.bar) {
        await mark("read the bar back");
        await key("ctrl+a");
        await key("ctrl+c");
        await sleep(500);
        kept = (tool("xclip", ["-o", "-selection", "clipboard"]).stdout ?? "").trim();
      }
      const right = plan.bar ? kept === "abc" && !atC.length : atC.join("") === "abc";
      await mark("Escape");
      const count = heard().length;
      let escaped = false;
      if (plan.bar) {
        await key("Escape");
        for (const end = Date.now() + 2_000; Date.now() < end && !escaped; await sleep(100)) escaped = !barOpen();
      } else {
        await key("Escape");
        await sleep(600);
        escaped = heard().slice(count).join(" ") === "Escape";
      }
      await mark("end");
      row.detail = `letters ${right ? "right" : `wrong (bar has ${kept.length} characters, C had ${atC.length} keys)`}, Escape ${escaped ? "right" : "wrong"}`;
      row.ok = right && escaped;
      }
    }
    row.moves = watch.lines.filter((line) => / FocusIn /.test(line)).length;
  } catch (error) {
    row.error ??= error.message;
  } finally {
    client?.close();
    pointer?.close();
    server.close();
    server.closeAllConnections();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true });
  }
  finish();
  function finish() {
  row.verdict = row.missed ? "MISS" : row.error ? "NOT RUN" : row.ok ? "PASS" : "FAIL";
  console.log(`${row.verdict} | ${side} | ${plan.id} | round ${round} | ${row.detail ?? ""} | FocusIn events ${row.moves ?? "?"}${row.error ? ` | ${row.error}` : ""}`);
  if (row.outside && round === 1) console.log(`      ${row.outside}`);
  if (row.error) for (const name of ["keyboard", "watch", "sway"]) if (existsSync(`${file}.${name}.log`)) for (const line of readFileSync(`${file}.${name}.log`, "utf8").trim().split("\n").slice(-4)) if (line) console.log(`      ${name}: ${line.slice(0, 200)}`);
  const trace = `${file}.focus.txt`;
  if (existsSync(trace) && (round === 1 || row.verdict !== "PASS") && !(round > 2)) {
    const lines = readFileSync(trace, "utf8").trim().split("\n");
    const shown = lines.length > 90 ? [...lines.slice(0, 45), `      ... ${lines.length - 90} more lines ...`, ...lines.slice(-45)] : lines;
    for (const line of shown) console.log(`      ${line}`);
  }
  if (round === 1 && !plan.start && existsSync(`${file}.sway.log`)) {
    const said = readFileSync(`${file}.sway.log`, "utf8").split("\n").filter((line) => /sway version|wlroots|focus|xwm|XWM/i.test(line));
    for (const line of said.slice(0, 12)) console.log(`      sway: ${line.slice(0, 200)}`);
  }
  if (row.order) console.log(`      ${row.order}`);
  if (row.facts) {
    for (const fact of row.facts) console.log(`      ${fact.slice(0, 7000)}`);
    for (const line of readFileSync(`${file}.app.log`, "utf8").trimEnd().split("\n").slice(-60)) console.log(`      app: ${line.slice(0, 260)}`);
    for (const line of readFileSync(`${file}.sway.log`, "utf8").split("\n").filter((l) => /xwm|xwayland|focus|map/i.test(l)).slice(-60)) console.log(`      sway: ${line.slice(0, 220)}`);
  } else if (plan.start && !row.error) {
    rmSync(`${file}.sway.log`, { force: true });
  }
  }
}

mkdirSync(out, { recursive: true });
const misses = (side) => (existsSync(join(out, "..", `misses-${side}`)) ? readFileSync(join(out, "..", `misses-${side}`), "utf8").trim().split("\n").length : 0);
const spent = () => Date.now() > ended || (process.env.STARTS && ["with", "without"].some((side) => misses(side) >= 4));
if (!process.env.STARTS) for (let round = 1; round <= 3; round += 1) for (const plan of CONTROLS) if (!spent()) await once("control", plan, round);
for (let round = 1; round <= Math.max(ROUNDS, ...CASES.map(roundsOf)); round += 1) {
  for (const plan of CASES) if (round <= roundsOf(plan)) for (const side of round % 2 ? ["without", "with"] : ["with", "without"]) if (!spent()) await once(side, plan, round);
}
writeFileSync(join(out, "results.json"), JSON.stringify(rows, null, 1));
let complete = true;
const sum = (side, plan, wanted) => {
  const mine = rows.filter((row) => row.side === side && row.id === plan.id);
  const passed = mine.filter((row) => row.verdict === "PASS").length;
  const ran = mine.filter((row) => row.verdict !== "NOT RUN").length;
  if (ran < wanted) complete = false;
  return `${plan.id}=${ran < wanted ? "NOT RUN" : passed === wanted ? "PASS" : "FAIL"} ${passed}/${wanted}`;
};
const parts = process.env.STARTS ? [] : [`control: ${CONTROLS.map((plan) => sum("control", plan, 3)).join(", ")}`];
for (const side of ["without", "with"]) parts.push(`${side}: ${CASES.map((plan) => sum(side, plan, roundsOf(plan))).join(", ")}`);
writeFileSync(join(out, "verdict.txt"), `VERDICT ${complete ? "complete" : "INCOMPLETE"} | ${parts.join(" | ")}\n`);
