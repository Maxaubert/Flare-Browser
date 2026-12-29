// What Bitwarden (2026.11.0) does for "Unlock account" and after the unlock: a window at its own popup page, and its end.
const page = chrome.runtime.getURL('popup.html');
const mine = () => chrome.tabs.query({ url: `${page}*` });
const born = Math.random();
const gone = [];
chrome.windows.onRemoved.addListener((id) => gone.push(id));
const todo = {
  born: async () => born,
  open: async () => {
    await chrome.windows.create({ type: 'popup', focused: true, width: 380, height: 630, url: `${page}?uilocation=popout#/lock` });
    return 'asked';
  },
  // The whole of it: the place is worked out from the page's own window.
  'open-placed': async (sender) => {
    const w = await chrome.windows.get(sender.tab.windowId, { populate: true });
    const o = { type: 'popup', focused: true, width: 380, height: 630, left: w.left + w.width - 395, top: w.top + 90 };
    const said = await new Promise((ok) => chrome.windows.create({ ...o, url: `${page}?uilocation=popout&singleActionPopout=auth_unlockExtension` }, () => ok(chrome.runtime.lastError?.message || 'no error')));
    return { window: [w.left, w.top, w.width, w.height], at: [o.left, o.top], said };
  },
  // For a passkey (2026-12-29): Bitwarden goes on with the window's `id`, and hears by it that the window was closed.
  passkey: async () => {
    const o = { type: 'popup', focused: true, width: 380, height: 570, url: `${page}?uilocation=popout#/fido2` };
    const w = await new Promise((ok) => chrome.windows.create(o, ok));
    const [t] = await mine();
    return { id: w.id, its: t.windowId, tab: w.tabs[0].id === t.id };
  },
  'passkey-promise': async () => {
    const w = await chrome.windows.create({ type: 'popup', url: 'popup.html?uilocation=popout#/fido2' });
    const [t] = await mine();
    return { id: w.id, its: t.windowId, tab: w.tabs[0].id === t.id };
  },
  gone: async () => gone,
  // A second "Unlock account" while the window is open: Bitwarden puts it in front and in its place again.
  again: async () => {
    const [t] = await mine();
    const o = { focused: true, width: 600, height: 630, left: 40, top: 90 };
    return new Promise((ok) => chrome.windows.update(t.windowId, o, () => ok(chrome.runtime.lastError?.message || 'no error')));
  },
  remove: async () => {
    const all = await mine();
    for (const t of all) await chrome.windows.remove(t.windowId);
    return all.length;
  },
  'remove-page': async (sender) => {
    chrome.windows.remove(sender.tab.windowId);
    return 'asked';
  },
};
chrome.runtime.onMessage.addListener((what, sender, answer) => {
  todo[what](sender).then((ok) => answer({ what, ok }), (e) => answer({ what, error: String(e) }));
  return true;
});
