// The probe's popup page. It asks the service worker for its token (which also wakes it), then reads the
// token the worker stored in chrome.storage, so a match shows the popup reads the worker's storage and not
// its own. Every result lands in #out as JSON and the title says when it is done.
async function attempt(out, name, fn) {
  try {
    const value = await fn();
    out[name] = { ok: value === undefined ? null : value };
  } catch (e) {
    out[name] = { err: String((e && e.message) || e) };
  }
}

(async () => {
  const out = { href: location.href };
  const nonce = 'popup-' + Date.now();
  await attempt(out, 'runtime.sendMessage', () => chrome.runtime.sendMessage({ nonce }));
  await attempt(out, 'storage.local.get', () => chrome.storage.local.get(null));
  await attempt(out, 'tabs.query(active,currentWindow)', async () =>
    (await chrome.tabs.query({ active: true, currentWindow: true })).map((t) => ({
      id: t.id,
      url: t.url,
      title: t.title,
    }))
  );
  await attempt(out, 'tabs.query', async () =>
    (await chrome.tabs.query({})).map((t) => ({ id: t.id, url: t.url, active: t.active }))
  );
  await attempt(out, 'action.getBadgeText', () => chrome.action.getBadgeText({}));
  await attempt(out, 'windows.getCurrent', async () => {
    const w = await chrome.windows.getCurrent();
    return { id: w.id, type: w.type, focused: w.focused };
  });
  const sw = out['runtime.sendMessage'].ok;
  const st = out['storage.local.get'].ok;
  out.workerTokenMatches = !!(sw && st && sw.swToken && sw.swToken === st.swToken);
  document.getElementById('out').textContent = JSON.stringify(out);
  document.title = 'fb-probe popup done';
})();
