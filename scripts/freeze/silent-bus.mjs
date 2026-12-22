import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { CALL, ERROR, NO_REPLY_EXPECTED, REPLY, decode, encode, messageLength } from "./dbus-wire.mjs";

const BUS = { destination: "org.freedesktop.DBus", path: "/org/freedesktop/DBus", interface: "org.freedesktop.DBus" };
const DO_NOT_QUEUE = 4;
const PRIMARY_OWNER = 1;

export function socketOf(address) {
  for (const option of address.split(";")) {
    if (!option.startsWith("unix:")) continue;
    const parts = new Map(option.slice(5).split(",").map((part) => part.split("=", 2)));
    if (parts.has("path")) return decodeURIComponent(parts.get("path"));
    if (parts.has("abstract")) return `\0${decodeURIComponent(parts.get("abstract"))}`;
  }
  throw new Error(`no unix socket in the bus address ${address}`);
}

const STARTS_NO_SERVICE = `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
`;

export async function startPrivateBus() {
  const folder = mkdtempSync(join(tmpdir(), "ardia-bus-"));
  const config = join(folder, "bus.conf");
  writeFileSync(config, STARTS_NO_SERVICE);
  const daemon = spawn("dbus-daemon", [`--config-file=${config}`, "--nofork", "--print-address=1"], { stdio: ["ignore", "pipe", "ignore"] });
  const failed = once(daemon, "error").then(([error]) => Promise.reject(error));
  const ended = once(daemon, "exit").then(([code]) => Promise.reject(new Error(`dbus-daemon ended with code ${code} before it was ready`)));
  const address = await Promise.race([once(createInterface({ input: daemon.stdout }), "line").then(([line]) => line.trim()), failed, ended]);
  failed.catch(() => {});
  ended.catch(() => {});
  return {
    address,
    async stop() {
      rmSync(folder, { recursive: true, force: true });
      if (daemon.exitCode !== null || daemon.signalCode !== null) return;
      const gone = once(daemon, "exit");
      daemon.kill("SIGKILL");
      await gone;
    },
  };
}

export class BusClient {
  #socket;
  #pending = Buffer.alloc(0);
  #ready = false;
  #serial = 0;
  #answers = new Map();
  #onCall;

  constructor(socket, onCall) {
    this.#socket = socket;
    this.#onCall = onCall;
  }

  static async connect(address, onCall = () => {}) {
    const socket = net.createConnection(socketOf(address));
    await once(socket, "connect");
    const client = new BusClient(socket, onCall);
    const signedIn = new Promise((resolve, reject) => {
      socket.on("data", (chunk) => client.#read(chunk, resolve, reject));
      socket.on("error", (error) => client.#fail(error, reject));
      socket.on("close", () => client.#fail(new Error("the bus closed the connection"), reject));
    });
    socket.write(`\0AUTH EXTERNAL ${Buffer.from(String(process.getuid())).toString("hex")}\r\n`);
    await signedIn;
    await client.call({ ...BUS, member: "Hello" });
    return client;
  }

  #fail(error, reject) {
    reject(error);
    for (const { reject: refuse } of this.#answers.values()) refuse(error);
    this.#answers.clear();
  }

  #read(chunk, resolve, reject) {
    this.#pending = Buffer.concat([this.#pending, chunk]);
    if (!this.#ready) {
      const end = this.#pending.indexOf("\r\n");
      if (end < 0) return;
      const line = this.#pending.toString("latin1", 0, end);
      this.#pending = this.#pending.subarray(end + 2);
      if (!line.startsWith("OK ")) return reject(new Error(`the bus refused to sign in: ${line}`));
      this.#ready = true;
      this.#socket.write("BEGIN\r\n");
      resolve();
    }
    for (let length = messageLength(this.#pending); length !== null; length = messageLength(this.#pending)) {
      const message = decode(this.#pending.subarray(0, length));
      this.#pending = this.#pending.subarray(length);
      if (message.type === CALL) this.#onCall(message);
      else if (message.type === REPLY || message.type === ERROR) {
        const answer = this.#answers.get(message.replySerial);
        this.#answers.delete(message.replySerial);
        if (message.type === REPLY) answer?.resolve(message);
        else answer?.reject(new Error(message.error));
      }
    }
  }

  call({ body, ...fields }) {
    const serial = ++this.#serial;
    const answered = new Promise((resolve, reject) => this.#answers.set(serial, { resolve, reject }));
    this.#socket.write(encode({ type: CALL, serial, fields, body }));
    return answered;
  }

  refuse(call) {
    this.#socket.write(encode({
      type: ERROR,
      serial: ++this.#serial,
      flags: NO_REPLY_EXPECTED,
      fields: { error: "org.freedesktop.DBus.Error.Failed", replySerial: call.serial, destination: call.sender },
    }));
  }

  async own(name) {
    const reply = await this.call({ ...BUS, member: "RequestName", body: [["s", name], ["u", DO_NOT_QUEUE]] });
    if (reply.body.readUInt32LE(0) !== PRIMARY_OWNER) throw new Error(`${name} already has an owner on this bus`);
  }

  close() {
    this.#socket.destroy();
  }
}

export class SilentServices {
  #clients = new Map();
  #released = false;
  #waiting = new Set();
  calls = [];

  static async start(address, names) {
    const silent = new SilentServices();
    try {
      for (const name of names) {
        const client = await BusClient.connect(address, (call) => silent.#asked(name, call));
        silent.#clients.set(name, client);
        await client.own(name);
      }
    } catch (error) {
      silent.close();
      throw error;
    }
    return silent;
  }

  #asked(name, call) {
    const held = !(call.flags & NO_REPLY_EXPECTED);
    const entry = { name, member: `${call.interface ?? ""}.${call.member}`, path: call.path, call, held };
    this.calls.push(entry);
    if (this.#released) this.#answer(entry);
    for (const check of [...this.#waiting]) check();
  }

  #answer(entry) {
    if (!entry.held) return;
    entry.held = false;
    this.#clients.get(entry.name).refuse(entry.call);
  }

  holding(name) {
    return this.calls.filter((entry) => entry.held && (name === undefined || entry.name === name));
  }

  asked(name) {
    return new Promise((resolve) => {
      const check = () => {
        const [entry] = this.holding(name);
        if (!entry) return;
        this.#waiting.delete(check);
        resolve(entry);
      };
      this.#waiting.add(check);
      check();
    });
  }

  release() {
    this.#released = true;
    for (const entry of this.calls) this.#answer(entry);
  }

  close() {
    for (const client of this.#clients.values()) client.close();
  }
}
