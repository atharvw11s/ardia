const byTarget = [
  [/dbus|\/bus\b/, "desktop bus"],
  [/X11-unix/, "display server"],
  [/wayland-/, "display server"],
  [/pulse|pipewire/, "sound server"],
  [/pasteboard/i, "clipboard"],
  [/windowserver|coregraphics|skylight/i, "window server"],
  [/securityd|trustd|keyring/i, "keychain"],
  [/launchservices|lsd\b|coreservicesd/i, "installed apps"],
  [/^socket:inet/, "network"],
];

const byModule = [
  [/^SkyLight$/, "window server"],
  [/^(Security|libsecurity.*)$/, "keychain"],
  [/^(LaunchServices|CoreServicesInternal)$/, "installed apps"],
  [/^FSEvents$/, "file events"],
  [/^(ViewBridge|HIServices)$/, "panel service"],
  [/^(Metal|IOSurface|AGX.*|IOKit)$/, "graphics driver"],
];

const byKind = {
  file: "disk",
  flush: "disk",
  library: "disk",
  process: "another program",
  dns: "network",
  sleep: "sleep",
  condition: "own thread",
  semaphore: "own thread",
  join: "own thread",
  lock: "own thread",
};

const pasteboard = /pasteboard/i;
const carrier = /^(libsystem_.*|libxpc|libdispatch|libobjc.*|CoreFoundation|Foundation)(\.dylib)?$/;
const memoryOnly = /^\/(proc|sys)\/|^\/memfd:|^\/dev\/(shm\/|null|urandom)/;

export function serviceOf({ kind, target = "", stack = [] }) {
  if ((kind === "file" || kind === "flush") && memoryOnly.test(target)) return "kernel";
  if (kind === "file" || kind === "flush" || kind === "library") return "disk";
  const named = byTarget.find(([pattern]) => pattern.test(target));
  if (named) return named[1];
  if (stack.some(({ name }) => pasteboard.test(name))) return "clipboard";
  const asked = stack.find(({ module }) => !carrier.test(module));
  const owner = asked && byModule.find(([pattern]) => pattern.test(asked.module));
  return owner?.[1] ?? byKind[kind] ?? "other";
}

export function countByService(waits) {
  const counts = new Map();
  for (const wait of waits) {
    const service = serviceOf(wait);
    counts.set(service, (counts.get(service) ?? 0) + wait.count);
  }
  return Object.fromEntries([...counts].sort(([a], [b]) => a.localeCompare(b)));
}
