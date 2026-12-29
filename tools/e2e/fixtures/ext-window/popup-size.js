// As Bitwarden's page does as it starts in a window of its own: it asks for the width it likes.
chrome.windows.getCurrent().then((w) => chrome.windows.update(w.id, { width: 600 }, () => {
  document.documentElement.setAttribute('data-fb-update', chrome.runtime.lastError?.message || 'no error');
}));
