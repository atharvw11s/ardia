import { createHash } from "node:crypto";
import http from "node:http";

export const UPLOAD_BYTES = 16 * 1024 * 1024;
export const UPLOAD_STEP = 12 * 1024;
export const DOWNLOAD_BYTES = 64 * 1024 * 1024;
const SOCKET_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

export const KINDS = {
  edit: { action: 'done("edited"); addEventListener("beforeunload", (event) => { event.preventDefault(); event.returnValue = true; });' },
  form: { form: true },
  socket: {
    action: `const socket = new WebSocket("ws://" + location.host + "/socket/" + name);
      socket.onmessage = (event) => { socket.send("seen-" + event.data); if (state === "start") done("connected"); else state = event.data; };`,
  },
  lock: { action: 'navigator.locks.request("editing-" + name, () => { done("holding"); return new Promise(() => {}); });' },
  download: { action: 'const link = document.createElement("a"); link.href = "/file/" + name; link.download = name + ".bin"; link.click(); done("downloading");' },
  upload: {
    action: `done("uploading");
      fetch("/upload/" + name, { method: "POST", body: new Uint8Array(${UPLOAD_BYTES}).fill(103) })
        .then((answer) => { state = answer.ok ? "saved" : "failed"; }, () => { state = "failed"; });`,
  },
  plain: { action: 'done("read");' },
  untouched: { ready: 'addEventListener("beforeunload", (event) => { event.preventDefault(); event.returnValue = true; });' },
  draft: {
    action: 'localStorage.setItem("draft-" + name, "moved to Friday"); done("edited");',
    ready: `if (localStorage.getItem("draft-" + name) === "moved to Friday") { state = "restored"; document.body.className = "done"; addEventListener("beforeunload", (event) => { event.preventDefault(); event.returnValue = true; }); }`,
  },
  closedSocket: {
    action: `const socket = new WebSocket("ws://" + location.host + "/socket/" + name);
      socket.onmessage = () => { socket.onclose = () => done("closed"); socket.close(); };`,
  },
  front: {
    front: true,
    ready: `setInterval(async () => {
        if (document.visibilityState !== "visible") return;
        const locks = await navigator.locks.query();
        report("locks", { held: locks.held.map((lock) => lock.name) });
      }, 5000);`,
  },
};

const css = ([r, g, b]) => `rgb(${r}, ${g}, ${b})`;

export const startColour = (index) => [255, 10 + 17 * (index % 15), index < 15 ? 200 : 90];
export const doneColour = (index) => [20, 10 + 17 * (index % 15), index < 15 ? 120 : 230];

export function pageScript({ name, kind, state = "start" }) {
  const spec = KINDS[kind];
  return `
const name = ${JSON.stringify(name)};
const id = crypto.randomUUID().slice(0, 8);
let state = ${JSON.stringify(state)};
const report = (type, extra = {}) => fetch("/report", { method: "POST", keepalive: true, cache: "no-store",
  body: JSON.stringify({ name, id, state, type, used: navigator.userActivation.hasBeenActive, ...extra }) }).catch(() => {});
const done = (next) => { state = next; document.body.className = "done"; report("done"); };
document.addEventListener("visibilitychange", () => report(document.visibilityState === "visible" ? "shown" : "hidden"));
document.getElementById("act").addEventListener("click", (event) => {
  if (${Boolean(spec.front)}) return report("beat", { trusted: event.isTrusted });
  if (state !== "start") { event.preventDefault(); return report("touched", { trusted: event.isTrusted }); }
  ${spec.form ? "" : spec.action ?? ""}
});
${spec.ready ?? ""}
requestAnimationFrame(() => requestAnimationFrame(() => report("loaded")));
`;
}

export function pageHtml({ name, kind, index, state = "start" }) {
  const spec = KINDS[kind];
  const button = `<button id="act" type="${spec.form && state === "start" ? "submit" : "button"}">${name}</button>`;
  const body = spec.form && state === "start" ? `<form method="post" action="/receipt/${name}"><input type="hidden" name="sku" value="local">${button}</form>` : button;
  return `<!doctype html><html><head><meta charset="utf-8"><title>${name}</title><link rel="icon" href="data:,"><style>
html, body, form { margin: 0; height: 100%; }
#act { position: fixed; inset: 0; width: 100%; height: 100%; border: 0; outline: 0; appearance: none; font: 20px sans-serif; background: ${css(startColour(index))}; }
.done #act { background: ${css(doneColour(index))}; }
</style></head><body class="${state === "start" ? "" : "done"}">${body}<script>${pageScript({ name, kind, state })}</script></body></html>`;
}

function encodeText(text) {
  const body = Buffer.from(text);
  if (body.length > 125) throw new Error("socket messages stay short here");
  return Buffer.concat([Buffer.from([0x81, body.length]), body]);
}

export function decodeFrames(buffer) {
  const messages = [];
  let at = 0;
  while (buffer.length - at >= 6) {
    const opcode = buffer[at] & 0x0f;
    const length = buffer[at + 1] & 0x7f;
    if (length > 125) throw new Error("socket messages stay short here");
    if (buffer.length - at < 6 + length) break;
    const mask = buffer.subarray(at + 2, at + 6);
    const body = Buffer.from(buffer.subarray(at + 6, at + 6 + length)).map((byte, i) => byte ^ mask[i % 4]);
    messages.push({ opcode, text: body.toString() });
    at += 6 + length;
  }
  return { messages, rest: buffer.subarray(at) };
}

export async function startPages(specs, { updateMs = 20_000, stepMs = 2_000 } = {}) {
  const byName = new Map(specs.map((spec, index) => [spec.name, { ...spec, index }]));
  const facts = new Map(specs.map(({ name }) => [name, { gets: 0, posts: 0, socket: null, upload: null, download: null }]));
  const reports = [];
  const listeners = new Set();
  const sockets = new Set();
  let released = false;
  const timers = new Set();
  const every = (ms, run) => {
    const timer = setInterval(run, ms);
    timers.add(timer);
    return () => {
      clearInterval(timer);
      timers.delete(timer);
    };
  };

  const server = http.createServer((req, res) => {
    const [, route, name] = new URL(req.url, "http://127.0.0.1").pathname.split("/");
    const page = byName.get(name);
    const fact = facts.get(name);
    if (route === "report") {
      let text = "";
      req.on("data", (chunk) => (text += chunk));
      req.on("end", () => {
        const report = { ...JSON.parse(text), at: Date.now(), seq: reports.length };
        reports.push(report);
        res.writeHead(204, { "Cache-Control": "no-store" }).end();
        for (const listener of listeners) listener(report);
      });
      return;
    }
    if (!page) return void res.writeHead(404).end();
    const html = (state) => {
      const body = pageHtml({ ...page, state });
      res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "Content-Length": Buffer.byteLength(body) }).end(body);
    };
    if (route === "page") {
      fact.gets += 1;
      return html("start");
    }
    if (route === "receipt") {
      if (req.method !== "POST") return void res.writeHead(405).end();
      fact.posts += 1;
      req.resume();
      req.on("end", () => html("receipt"));
      return;
    }
    if (route === "file") {
      const download = { open: true, sent: 0, requests: (fact.download?.requests ?? 0) + 1 };
      fact.download = download;
      res.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Disposition": `attachment; filename="${name}.bin"`, "Content-Length": DOWNLOAD_BYTES });
      const send = () => {
        res.write(Buffer.alloc(1024, 7));
        download.sent += 1024;
      };
      send();
      const stop = every(1_000, send);
      res.on("close", () => {
        download.open = false;
        stop();
      });
      return;
    }
    if (route === "upload") {
      fact.posts += 1;
      const upload = { open: true, received: 0, declared: Number(req.headers["content-length"] ?? 0), ended: "still going" };
      fact.upload = upload;
      const stop = every(stepMs, () => {
        const part = req.read(UPLOAD_STEP) ?? req.read();
        if (part) upload.received += part.length;
      });
      const count = (chunk) => (upload.received += chunk.length);
      upload.release = () => {
        stop();
        req.removeAllListeners("readable");
        req.on("data", count);
        req.resume();
      };
      req.on("end", () => {
        stop();
        upload.open = false;
        upload.ended = "complete";
        res.writeHead(200).end("saved");
      });
      req.on("close", () => {
        stop();
        if (upload.open) upload.ended = "cut off";
        upload.open = false;
      });
      req.on("error", () => {});
      req.on("readable", () => {});
      return;
    }
    res.writeHead(404).end();
  });

  server.on("upgrade", (req, socket) => {
    const name = req.url.split("/").pop();
    const fact = facts.get(name);
    if (!fact) return void socket.destroy();
    const accept = createHash("sha1").update(req.headers["sec-websocket-key"] + SOCKET_GUID).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const line = { open: true, sent: 0, answered: 0 };
    fact.socket = line;
    let rest = Buffer.alloc(0);
    sockets.add(socket);
    const send = () => {
      socket.write(encodeText(`update-${line.sent}`));
      line.sent += 1;
    };
    const stop = every(updateMs, send);
    socket.on("data", (chunk) => {
      const read = decodeFrames(Buffer.concat([rest, chunk]));
      rest = read.rest;
      for (const { opcode, text } of read.messages) {
        if (opcode === 8) socket.end(Buffer.from([0x88, 0]));
        else if (text.startsWith("seen-")) line.answered += 1;
      }
    });
    socket.on("error", () => {});
    socket.on("close", () => {
      line.open = false;
      sockets.delete(socket);
      stop();
    });
    send();
  });

  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const origin = `http://127.0.0.1:${server.address().port}`;
  return {
    origin,
    url: (name) => `${origin}/page/${name}`,
    page: (name) => byName.get(name),
    facts: (name) => {
      const { gets, posts, socket, upload, download } = facts.get(name);
      return { gets, posts, socket: socket && { ...socket }, upload: upload && { open: upload.open, received: upload.received, declared: upload.declared, ended: upload.ended }, download: download && { ...download } };
    },
    reports: (name, type) => reports.filter((report) => (!name || report.name === name) && (!type || report.type === type)),
    mark: () => reports.length,
    since: (mark, name) => reports.filter((report) => report.seq >= mark && report.name === name),
    onReport: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    releaseUploads: () => {
      released = true;
      for (const fact of facts.values()) if (fact.upload?.open) fact.upload.release();
    },
    close: () =>
      new Promise((resolve) => {
        for (const timer of timers) clearInterval(timer);
        for (const socket of sockets) socket.destroy();
        server.close(resolve);
        server.closeAllConnections();
      }),
  };
}
