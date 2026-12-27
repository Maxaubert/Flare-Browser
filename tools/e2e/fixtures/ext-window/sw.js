// What Bitwarden (2026.11.0) does for "Unlock account" and after the unlock: a window at its own popup page, and its end.
const page = chrome.runtime.getURL('popup.html');
const mine = () => chrome.tabs.query({ url: `${page}*` });
const born = Math.random();
const todo = {
  born: async () => born,
  open: async () => {
    await chrome.windows.create({ type: 'popup', focused: true, width: 380, height: 630, url: `${page}?uilocation=popout#/lock` });
    return 'asked';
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
