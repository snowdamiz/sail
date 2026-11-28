const root = document.documentElement;
const status = document.querySelector("#status");
const params = new URLSearchParams(location.search);
const backend = params.get("backend") ?? "auto";
root.dataset.graphics = backend;

const incumbent = params.get("incumbent");
const loopback = new Set(["localhost", "127.0.0.1", "[::1]"]);
if (incumbent && loopback.has(location.hostname)) {
  if (URL.canParse(incumbent)) {
    const target = new URL(incumbent);
    if (
      ["http:", "https:"].includes(target.protocol) &&
      loopback.has(target.hostname) &&
      target.origin !== location.origin &&
      !target.username &&
      !target.password
    ) {
      const link = document.querySelector("#incumbent");
      link.href = target.href;
      link.hidden = false;
    }
  }
}

const chatServer = params.get("server") ?? (params.get("mode") === "chat" ? location.origin : null);

// Strip one-time credentials/tokens from the URL bar immediately after reading them.
const credential = params.get("credential");
const token = params.get("token");
if (credential || token) {
  const scrubbed = new URL(location.href);
  scrubbed.searchParams.delete("credential");
  scrubbed.searchParams.delete("token");
  history.replaceState(null, "", scrubbed.href);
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
      incumbentUrl: incumbent ?? chatServer,
      threadId: params.get("thread") ?? undefined,
      environmentId: params.get("environment") ?? undefined,
      credential: credential ?? undefined,
      token: token ?? undefined,
    };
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
