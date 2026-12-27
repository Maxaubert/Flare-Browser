// The page's test script says what the worker is to do, as Bitwarden's inline menu does.
document.addEventListener('fb-ask', (e) => {
  chrome.runtime.sendMessage(String(e.detail)).then(
    (r) => document.documentElement.setAttribute('data-fb-said', JSON.stringify(r)),
    (x) => document.documentElement.setAttribute('data-fb-said', JSON.stringify({ error: String(x) })),
  );
});
document.documentElement.setAttribute('data-fb-window', chrome.runtime.id);
