import os, socket, subprocess, sys, threading, time
P = "/tmp/io-refuse.sock"; LINE = b'{"id":null,"error":{"code":"full","message":"Too many"}}\n'
open("/tmp/c.ts", "w").write('''import net from "node:net"; let n = 0; const next = () => { if (n++ >= 20) process.exit(0); const c = net.connect("/tmp/io-refuse.sock"); let got = "", opened = false; const say = (w: string) => { console.log(process.argv[2], w, "opened=" + opened, "read=" + (got !== "")); }; const t = setTimeout(() => { say("open"); c.destroy(); next(); }, 80); c.on("connect", () => { opened = true; c.write('{"id":1,"method":"hello"}\\n'); }); c.on("data", (d) => got += d); c.on("error", (e: any) => { clearTimeout(t); say("error " + e.message.replace(/ .tmp.*/, "")); c.destroy(); next(); }); }; next();''')
for mode in ("close", "half", "hold"):
    if os.path.exists(P): os.unlink(P)
    s = socket.socket(socket.AF_UNIX); s.bind(P); s.listen(16)
    def serve(s=s, mode=mode):
        while True:
            try: c, _ = s.accept()
            except OSError: return
            c.sendall(LINE)
            if mode == "close": c.close(); continue
            if mode == "half": c.shutdown(socket.SHUT_WR)
            def wait(c=c):
                c.settimeout(1)
                try:
                    while c.recv(4096): pass
                except OSError: pass
                c.close()
            threading.Thread(target=wait, daemon=True).start()
    threading.Thread(target=serve, daemon=True).start()
    out = subprocess.run([sys.argv[1], "/tmp/c.ts", mode], capture_output=True, text=True, timeout=60); s.close()
    from collections import Counter
    for k, v in Counter(out.stdout.split("\n")).items():
        if k: print("IO", v, k)
    print(out.stderr[-300:])
