// The probe's service worker. It writes a token of its own into chrome.storage when it starts, and answers
// every message with that token, the page's nonce and the result of each chrome.* call it tries. Every call
// is wrapped: an API that throws is recorded, never allowed to end the worker.
const SW_TOKEN = 'sw-' + Math.random().toString(36).slice(2) + '-' + Date.now();
const startup = {};

async function attempt(out, name, fn) {
  try {
    const value = await fn();
    out[name] = { ok: value === undefined ? null : value };
  } catch (e) {
    out[name] = { err: String((e && e.message) || e) };
  }
}

const stored = attempt(startup, 'storage.local.set', () =>
  chrome.storage.local.set({ swToken: SW_TOKEN, swStarted: Date.now() })
);

try {
  chrome.runtime.onInstalled.addListener((details) => {
    chrome.storage.local.set({ installedReason: details.reason }).catch(() => {});
  });
} catch (e) {
  startup['runtime.onInstalled'] = { err: String(e) };
}

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  (async () => {
    await stored;
    const calls = {};
    await attempt(calls, 'storage.local.get', () => chrome.storage.local.get(null));
    await attempt(calls, 'tabs.query', async () =>
      (await chrome.tabs.query({})).map((t) => ({
        id: t.id,
        windowId: t.windowId,
        active: t.active,
        url: t.url,
        title: t.title,
        status: t.status,
      }))
    );
    await attempt(calls, 'tabs.query(active,currentWindow)', async () =>
      (await chrome.tabs.query({ active: true, currentWindow: true })).map((t) => t.id)
    );
    await attempt(calls, 'action.setBadgeText', () => chrome.action.setBadgeText({ text: '7' }));
    await attempt(calls, 'action.getBadgeText', () => chrome.action.getBadgeText({}));
    await attempt(calls, 'action.setTitle', () => chrome.action.setTitle({ title: 'fb probe set' }));
    await attempt(calls, 'action.getTitle', () => chrome.action.getTitle({}));
    await attempt(calls, 'runtime.getManifest().version', () => chrome.runtime.getManifest().version);
    await attempt(calls, 'runtime.id', () => chrome.runtime.id);
    reply({
      from: 'service-worker',
      isWorker:
        typeof ServiceWorkerGlobalScope !== 'undefined' && self instanceof ServiceWorkerGlobalScope,
      nonce: msg && msg.nonce,
      swToken: SW_TOKEN,
      sender: {
        tabId: sender.tab ? sender.tab.id : null,
        url: sender.url || null,
        origin: sender.origin || null,
        frameId: sender.frameId === undefined ? null : sender.frameId,
      },
      startup,
      calls,
    });
  })();
  // The answer is sent later, from the async block.
  return true;
});
