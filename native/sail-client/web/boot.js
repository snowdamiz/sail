const root = document.documentElement;
const status = document.querySelector("#status");
const params = new URLSearchParams(location.search);
const backend = params.get("backend") ?? "auto";
root.dataset.graphics = backend;

// Strip one-time credentials/tokens from the URL bar immediately after reading them.
const credential = params.get("credential");
const token = params.get("token");
if (credential || token) {
  const scrubbed = new URL(location.href);
  scrubbed.searchParams.delete("credential");
  scrubbed.searchParams.delete("token");
  history.replaceState(null, "", scrubbed.href);
}

const loopback = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);

function resolveAllowedOriginUrl(raw) {
  if (!raw || !URL.canParse(raw)) {
    return null;
  }
  const target = new URL(raw);
  if (!["http:", "https:"].includes(target.protocol) || target.username || target.password) {
    return null;
  }
  const sameOrigin = target.origin === location.origin;
  const loopbackDev = loopback.has(location.hostname) && loopback.has(target.hostname);
  if (!sameOrigin && !loopbackDev) {
    return null;
  }
  return target;
}

const isHostedGpuiRoute = location.pathname === "/gpui" || location.pathname.startsWith("/gpui/");
const rawIncumbent = params.get("incumbent");
const safeIncumbent = resolveAllowedOriginUrl(rawIncumbent);
const incumbentHref = safeIncumbent
  ? safeIncumbent.href
  : isHostedGpuiRoute
    ? new URL("/", location.origin).href
    : null;
if (
  incumbentHref &&
  (isHostedGpuiRoute ||
    (safeIncumbent && loopback.has(location.hostname) && safeIncumbent.origin !== location.origin))
) {
  const link = document.querySelector("#incumbent");
  link.href = incumbentHref;
  link.hidden = false;
}

const rawServer = params.get("server");
let chatServer = null;
if (rawServer !== null) {
  const safeServer = resolveAllowedOriginUrl(rawServer);
  if (!safeServer) {
    root.dataset.error = "invalid-server";
    root.dataset.status = "failed";
    status.textContent = "Unsupported Sail server origin.";
    throw new Error("Refusing to connect to disallowed Sail server origin.");
  }
  chatServer = safeServer.href;
} else if (params.get("mode") === "chat" || (isHostedGpuiRoute && params.get("mode") !== "probe")) {
  chatServer = location.origin;
}

const timeout = setTimeout(() => {
  status.textContent = "The Sail GPUI client is taking longer than expected.";
}, 15000);

try {
  const wasm = await import("./sail_client.js");
  await wasm.default();
  if (chatServer) {
    const config = {
      serverUrl: chatServer,
      incumbentUrl: incumbentHref ?? chatServer,
      threadId: params.get("thread") ?? undefined,
      environmentId: params.get("environment") ?? undefined,
      credential: credential ?? undefined,
      token: token ?? undefined,
    };
    if (loopback.has(location.hostname)) {
      window.__sailClient = {
        forceDisconnect: () => wasm.force_disconnect(),
        cancelStream: () => wasm.cancel_stream(),
        retryNow: () => wasm.retry_now(),
        submitCredential: (value) => wasm.submit_credential(value),
        selectThread: (id) => wasm.select_thread(id),
        sendMessageProbe: (threadId, text) => wasm.send_message_probe(threadId, text),
        stopActiveRun: (threadId, activeRunId, supportsThreadStop) =>
          wasm.stop_active_run(threadId, activeRunId ?? undefined, Boolean(supportsThreadStop)),
      };
    }
    await wasm.start_chat(backend, JSON.stringify(config));
  } else {
    await wasm.start(backend);
  }
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  root.dataset.status = "ready";
} catch (error) {
  root.dataset.error ??= "startup";
  root.dataset.status = "failed";
  status.textContent = "The Sail GPUI client could not start.";
  console.error(error);
} finally {
  clearTimeout(timeout);
}
