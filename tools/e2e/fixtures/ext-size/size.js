// The size probe's popup (PR 17): like Bitwarden, its body's width is set from a script a moment after the start
// (Bitwarden reads it from storage), so the first measure gets it wrong; the popup shows only once its size settled.
// Bitwarden also reads innerHeight at its start and picks a shorter layout below 600: the e2e checks what it saw.
window.fbFirstHeight = innerHeight;
setTimeout(() => {
  document.body.style.width = '480px';
  document.title = 'fb size popup ready';
}, 60);
document.getElementById('kebab').addEventListener('click', () => {
  const m = document.getElementById('menu');
  m.hidden = !m.hidden;
});
document.getElementById('close').addEventListener('click', () => {
  document.getElementById('dialog').hidden = true;
});
