// The probe's content script. It marks the page in the DOM (the e2e reads the DOM from the page's own
// world, which cannot see this script's variables), reads chrome.storage, and relays a ping from the page
// to the service worker: the page sets data-fb-probe-nonce on <html> and fires `fb-probe-ping` on the
// document; the worker's answer lands in data-fb-probe-sw.
(() => {
  const root = document.documentElement;
  const set = (name, value) => root.setAttribute(name, typeof value === 'string' ? value : JSON.stringify(value));
  set('data-fb-probe-cs', 'ran');
  try {
    set('data-fb-probe-cs-id', chrome.runtime.id);
  } catch (e) {
    set('data-fb-probe-cs-id', 'error: ' + e);
  }
  try {
    chrome.storage.local
      .get(null)
      .then((v) => set('data-fb-probe-cs-storage', { ok: v }))
      .catch((e) => set('data-fb-probe-cs-storage', { err: String(e) }));
  } catch (e) {
    set('data-fb-probe-cs-storage', { err: String(e) });
  }
  document.addEventListener('fb-probe-ping', () => {
    const nonce = root.getAttribute('data-fb-probe-nonce');
    try {
      chrome.runtime
        .sendMessage({ nonce })
        .then((answer) => set('data-fb-probe-sw', answer === undefined ? { err: 'no answer' } : answer))
        .catch((e) => set('data-fb-probe-sw', { err: String((e && e.message) || e) }));
    } catch (e) {
      set('data-fb-probe-sw', { err: String(e) });
    }
  });
})();
