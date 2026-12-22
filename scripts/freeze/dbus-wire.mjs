const FIELD = { path: 1, interface: 2, member: 3, error: 4, replySerial: 5, destination: 6, sender: 7, signature: 8 };
const FIELD_NAMES = new Map(Object.entries(FIELD).map(([name, code]) => [code, name]));
const FIELD_TYPES = { path: "o", interface: "s", member: "s", error: "s", replySerial: "u", destination: "s", sender: "s", signature: "g" };
const FIXED_HEADER = 16;

export const CALL = 1;
export const REPLY = 2;
export const ERROR = 3;
export const NO_REPLY_EXPECTED = 1;

const aligned = (offset, to) => Math.ceil(offset / to) * to;

class Writer {
  bytes = [];
  align(to) {
    while (this.bytes.length % to) this.bytes.push(0);
  }
  u32(value) {
    this.align(4);
    this.bytes.push(value & 255, (value >>> 8) & 255, (value >>> 16) & 255, (value >>> 24) & 255);
  }
  string(text) {
    const raw = Buffer.from(text, "utf8");
    this.u32(raw.length);
    this.bytes.push(...raw, 0);
  }
  signature(text) {
    this.bytes.push(text.length, ...Buffer.from(text, "latin1"), 0);
  }
  value(type, value) {
    if (type === "u") this.u32(value);
    else if (type === "g") this.signature(value);
    else this.string(value);
  }
}

export function encode({ type, serial, flags = 0, fields = {}, body = [] }) {
  const content = new Writer();
  for (const [kind, value] of body) content.value(kind, value);
  const header = new Writer();
  const named = { ...fields, ...(body.length ? { signature: body.map(([kind]) => kind).join("") } : {}) };
  for (const [name, value] of Object.entries(named)) {
    header.align(8);
    header.bytes.push(FIELD[name]);
    header.signature(FIELD_TYPES[name]);
    header.value(FIELD_TYPES[name], value);
  }
  const start = new Writer();
  start.bytes.push("l".charCodeAt(0), type, flags, 1);
  start.u32(content.bytes.length);
  start.u32(serial);
  start.u32(header.bytes.length);
  start.bytes.push(...header.bytes);
  start.align(8);
  return Buffer.from([...start.bytes, ...content.bytes]);
}

export function messageLength(buffer) {
  if (buffer.length < FIXED_HEADER) return null;
  if (buffer[0] !== "l".charCodeAt(0)) throw new Error("only little-endian D-Bus messages are supported");
  const length = aligned(FIXED_HEADER + buffer.readUInt32LE(12), 8) + buffer.readUInt32LE(4);
  return buffer.length < length ? null : length;
}

export function decode(buffer) {
  const message = { type: buffer[1], flags: buffer[2], serial: buffer.readUInt32LE(8) };
  const end = FIXED_HEADER + buffer.readUInt32LE(12);
  let at = FIXED_HEADER;
  while (at < end) {
    at = aligned(at, 8);
    const name = FIELD_NAMES.get(buffer[at]);
    const typeLength = buffer[at + 1];
    const type = buffer.toString("latin1", at + 2, at + 2 + typeLength);
    at += 3 + typeLength;
    let value;
    if (type === "g") {
      value = buffer.toString("latin1", at + 1, at + 1 + buffer[at]);
      at += buffer[at] + 2;
    } else {
      at = aligned(at, 4);
      const number = buffer.readUInt32LE(at);
      at += 4;
      if (type === "u") value = number;
      else if (type === "s" || type === "o") {
        value = buffer.toString("utf8", at, at + number);
        at += number + 1;
      } else throw new Error(`a D-Bus header field has type ${type}`);
    }
    if (name) message[name] = value;
  }
  message.body = buffer.subarray(aligned(end, 8));
  return message;
}
