import glob, http.server, itertools, json, os, re, socket, struct, subprocess, sys, threading, time, urllib.parse, urllib.request
import psutil, websocket
app, work = sys.argv[1], sys.argv[2]; t0 = time.monotonic()
def say(*a): print("IO", f"{time.monotonic() - t0:5.1f}s", *a, flush=True)
logs = []
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query); body = b"<!doctype html><title>held</title><body>held page</body>"
        if u.path == "/log": logs.append((q["p"][0], int(q["n"][0]), time.monotonic())); body = b""
        self.send_response(200); self.send_header("content-type", "text/html"); self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{srv.server_port}"; data = os.path.join(work, "scratch-data"); os.makedirs(data)
session = dict(version=2, profiles={"default": dict(id="default", name="Personal", color="#007AFF", icon=None, createdAt=1)}, profileOrder=["default"],
    windows=[dict(id="w1", profileId="default", incognito=False, sidebarOpen=True, frame=[80, 80, 1080, 720], createdAt=1, tabIds=[], activeTabIds={})], windowOrder=["w1"], focusedWindowId="w1",
    tabs=[], groups=[], splits=[], closedTabs=[], closedWindows=[], closedGroups=[], cleanedTabs=[],
    settings=dict(defaultProfileId="default", onboardingCompleted=True, cliControl=True, restoreSession=True, warnBeforeQuitting=False, warnBeforeClosingWindow=False, warnBeforeClosingLastTab=False))
json.dump(session, open(os.path.join(data, "session.json"), "w"))
open(os.path.join(app, "Ardia.test-build"), "w").close()
s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close()
log = open(os.path.join(work, "ardia.log"), "w")
proc = subprocess.Popen([os.path.join(app, "Ardia.exe"), "--no-onboarding"] + (["--enable-features=" + os.environ["IO_FEATURES"]] if os.environ.get("IO_FEATURES") else []), cwd=app, stdout=log, stderr=log,
    env={**os.environ, "ARDIA_DATA_DIR": data, "ARDIA_REMOTE_DEBUGGING_PORT": str(port), "ARDIA_TEST": "cdpTabsVisible=1", "RUST_LOG": "info"})
def wait(f, limit, what):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        try:
            r = f()
            if r: return r
        except Exception: pass
        time.sleep(.2)
    raise TimeoutError(what)
class Cdp:
    def __init__(self):
        v = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version", timeout=5))
        self.ws = websocket.create_connection(v["webSocketDebuggerUrl"], timeout=60, suppress_origin=True); self.ids = itertools.count(1)
    def __call__(self, method, session=None, **params):
        i = next(self.ids); m = dict(id=i, method=method, params=params)
        if session: m["sessionId"] = session
        self.ws.send(json.dumps(m))
        while True:
            r = json.loads(self.ws.recv())
            if r.get("id") == i:
                if "error" in r: raise RuntimeError(f"{method}: {r['error']}")
                return r["result"]
    def crash(self):
        k = self.ws.sock; k.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh", 1, 0)); k.close()
def pipe_name(): return next((p for p in os.listdir(r"\\.\pipe") if p.lower().startswith("ardia-control-")), None)
pn = wait(pipe_name, 90, "control pipe")
def call(method, **params):
    import ctypes
    for _ in range(100):
        try: f = open(r"\\.\pipe" + "\\" + pn, "r+b", buffering=0); break
        except OSError as e: why = e; ctypes.windll.kernel32.WaitNamedPipeW(r"\\.\pipe" + "\\" + pn, 200); time.sleep(.1)
    else: raise why
    with f:
        f.write((json.dumps(dict(id=1, method=method, params=params)) + "\n").encode()); b = b""
        while b"\n" not in b: b += f.read(65536)
    r = json.loads(b); return r.get("result", r)
import ctypes
K = ctypes.WinDLL("kernel32", use_last_error=True); K.OpenProcess.restype = ctypes.c_void_p; K.QueryProcessCycleTime.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulonglong)]; K.CloseHandle.argtypes = [ctypes.c_void_p]
def cycles(pid):
    h = K.OpenProcess(0x1000, False, pid)
    if not h: return 0
    v = ctypes.c_ulonglong(); K.QueryProcessCycleTime(h, ctypes.byref(v)); K.CloseHandle(h); return v.value
def calibrate():
    a = cycles(os.getpid()); b = time.perf_counter()
    while time.perf_counter() - b < 2: pass
    return (cycles(os.getpid()) - a) / (time.perf_counter() - b)
SPEED = calibrate(); say("one core is", f"{SPEED / 1e9:.2f} billion cycles a second")
def cpu():
    out = {}
    for p in [psutil.Process(proc.pid)] + psutil.Process(proc.pid).children(recursive=True):
        try:
            m = re.search(r"--type=(\S+)", " ".join(p.cmdline())); k = m.group(1) if m else "browser"
            if "crashpad" not in k: out[k] = out.get(k, 0) + cycles(p.pid) / SPEED
        except psutil.Error: pass
    return out
def measure(label, seconds=10):
    a = cpu(); b = time.monotonic(); time.sleep(seconds); c = cpu(); d = time.monotonic() - b
    n = [(x, t) for p, x, t in list(logs) if p == "beta" and t > b]
    rate = f"{(n[-1][0] - n[0][0]) / (n[-1][1] - n[0][1]):.1f} frames per second" if len(n) > 1 else f"{len(n)} page reports"
    say("MEASURE", label, "|", rate, "| CPU", {k: f"{100 * (c[k] - a.get(k, 0)) / d:.1f}%" for k in sorted(c)}, f"total {100 * (sum(c.values()) - sum(a.values())) / d:.1f}% of one core")
TICK = '(()=>{let n=0;const d=document.createElement("div");d.style.cssText="width:200px;height:200px;background:red";document.body.append(d);(function f(){n++;d.style.transform="translateX("+(n%300)+"px)";requestAnimationFrame(f)})();setInterval(()=>fetch("/log?p=beta&n="+n),1000)})()'
try:
    wait(lambda: call("status").get("started"), 60, "start"); say("version", call("status"))
    call("new_tab", url=base + "/shown"); time.sleep(3)
    c = wait(Cdp, 30, "debugging port")
    def attach(path):
        call("new_tab", url=base + path, background=True)
        t = wait(lambda: next((t for t in c("Target.getTargets")["targetInfos"] if t["url"].endswith(path) and t["type"] == "page"), None), 30, path)
        return c("Target.attachToTarget", targetId=t["targetId"], flatten=True)["sessionId"]
    a = attach("/alpha"); time.sleep(1.5)
    ev = lambda s, e: c("Runtime.evaluate", session=s, expression=e, awaitPromise=True, returnByValue=True)["result"].get("value")
    def six(f):
        out = []
        for i in range(6): b = time.monotonic(); f(i); out.append(str(round(1000 * (time.monotonic() - b))))
        return " ".join(out)
    raf = lambda i=0: ev(a, "new Promise(f=>requestAnimationFrame(()=>f(1)))")
    mouse = lambda kind, x=5, **k: c("Input.dispatchMouseEvent", session=a, type=kind, x=x, y=5, **k)
    def click(i): mouse("mouseMoved"); mouse("mousePressed", button="left", clickCount=1); mouse("mouseReleased", button="left", clickCount=1)
    def changed(i): ev(a, f"document.body.prepend('change {i} ');1"); raf()
    say("SWITCHES", [x for x in psutil.Process(proc.pid).cmdline() + sum([p.cmdline() for p in psutil.Process(proc.pid).children(recursive=True)], []) if "CDPScreenshot" in x][:2])
    say("visibility", ev(a, "document.visibilityState"))
    for label, f in (("1 rAF, untouched page", raf), ("2 click on blank area", click), ("3 rAF, one text change before each", changed), ("4 rAF, no further changes", raf), ("5 bare mouseMoved", lambda i: mouse("mouseMoved", 5 + i)), ("6 click on blank area", click)): say(label, "|", six(f))
    time.sleep(20)
    for n in (1, 2, 3): measure(f"idle held page {n}")
    import base64, io
    from PIL import Image
    for moving in (False, True):
        for beyond in (True, False):
            took = []; saw = set()
            for n in range(6):
                name = f"/f{int(moving)}{int(beyond)}{n}"; b = attach(name); time.sleep(.5)
                if moving: ev(b, TICK); time.sleep(1)
                c.ws.settimeout(12); z = time.monotonic(); ok = ""
                try:
                    im = Image.open(io.BytesIO(base64.b64decode(c("Page.captureScreenshot", session=b, captureBeyondViewport=beyond)["data"]))).convert("RGB"); saw.add(f"{im.width}x{im.height}:{len(im.getcolors(1 << 24))}")
                except Exception: ok = "!"; c.crash(); time.sleep(1); c = Cdp()
                took.append(f"{time.monotonic() - z:.1f}{ok}"); c.ws.settimeout(60)
                for t in c("Target.getTargets")["targetInfos"]:
                    if t["url"].endswith(name): c("Target.closeTarget", targetId=t["targetId"])
            say("FULL", "animated" if moving else "idle", "beyond the viewport" if beyond else "viewport", "| seconds, ! means no picture |", " ".join(took), "| size:colours", sorted(saw)[:4])
except Exception as e: say("PROBLEM", type(e).__name__, e, "exit", proc.poll())
finally:
    for p in psutil.Process(proc.pid).children(recursive=True) + [psutil.Process(proc.pid)] if proc.poll() is None else []:
        try: p.kill()
        except psutil.Error: pass
    log.close(); print(open(os.path.join(work, "ardia.log"), errors="replace").read()[-2500:])
