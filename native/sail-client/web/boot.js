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

// Browser clipboard and native file-picker helpers invoked by WASM.
window.__sailCopyText = (text) => {
  if (typeof text !== "string") return;
  try {
    navigator.clipboard?.writeText?.(text)?.catch?.(() => {});
  } catch {
    // Ignore permission errors in headless contexts.
  }
  if (loopback.has(location.hostname)) {
    window.__sailLastCopiedText = text;
  }
};

window.__sailPickFile = (onPicked) => {
  if (typeof onPicked !== "function") return;
  const input = document.createElement("input");
  input.type = "file";
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    const buffer = new Uint8Array(await file.arrayBuffer());
    onPicked(file.name, file.type || "application/octet-stream", buffer);
  };
  input.click();
};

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

const rawCaret = params.get("caret");
const parsedCaret =
  rawCaret !== null && /^\d+$/.test(rawCaret) ? Number.parseInt(rawCaret, 10) : undefined;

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
      draft: params.get("draft") ?? undefined,
      caret: parsedCaret,
      theme: params.get("theme") ?? undefined,
      locale: params.get("locale") ?? undefined,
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
        setTheme: (theme) => wasm.set_theme(theme),
        setLocale: (locale) => wasm.set_locale(locale),
        setDraft: (text, caretUtf16) =>
          wasm.set_draft(text, typeof caretUtf16 === "number" ? caretUtf16 : text.length),
        submitComposer: (mode) => wasm.submit_composer(mode ?? undefined),
        uploadAttachment: (name, mimeType, bytes) =>
          wasm.upload_attachment(
            name,
            mimeType,
            bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes),
          ),
        removeAttachment: (attachmentId) => wasm.remove_attachment(attachmentId),
        scrollToY: (y) => wasm.scroll_to_y(y),
        scrollToBottom: () => wasm.scroll_to_bottom(),
        selectTranscriptRange: (start, end) => wasm.select_transcript_range(start, end),
        copyTranscriptSelection: () => wasm.copy_transcript_selection(),
        copyFirstCodeBlock: () => wasm.copy_first_code_block(),
        toggleWrapFirstCodeBlock: () => wasm.toggle_wrap_first_code_block(),
        expandItem: (itemId) => wasm.expand_item(itemId),
        loadOlderHistory: () => wasm.load_older_history(),
        respondApproval: (requestId, decision) => wasm.respond_approval(requestId, decision),
        submitUserInput: (requestId, answers) =>
          wasm.submit_user_input(
            requestId,
            typeof answers === "string" ? answers : JSON.stringify(answers),
          ),
        dismissUserInput: (requestId) => wasm.dismiss_user_input(requestId),
        submitSecret: (turnItemId, secret) => wasm.submit_secret(turnItemId, secret),
        declineSecret: (turnItemId) => wasm.decline_secret(turnItemId),
        toggleSecretReveal: (turnItemId) => wasm.toggle_secret_reveal(turnItemId),
        forkThread: (runId, title) => wasm.fork_thread(runId ?? undefined, title ?? undefined),
        setModel: (instanceId, model) => wasm.set_model(instanceId, model),
        setRuntimeMode: (mode) => wasm.set_runtime_mode(mode),
        setInteractionMode: (mode) => wasm.set_interaction_mode(mode),
        editQueuedRun: (runId, newText) => wasm.edit_queued_run(runId, newText),
        cancelQueuedRun: (runId) => wasm.cancel_queued_run(runId),
        steerQueuedRun: (runId) => wasm.steer_queued_run(runId),
        resumeQueue: () => wasm.resume_queue(),
        resumeThread: () => wasm.resume_thread(),
        forceStopThread: () => wasm.force_stop_thread(),
        acceptMention: (index) => wasm.accept_mention(index),
        toggleShortcuts: () => wasm.toggle_shortcuts(),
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
