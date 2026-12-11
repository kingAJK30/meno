// Typeset math, and give the pages the TUI's keys.
function typeset(root) {
  if (!window.katex) return;
  (root || document).querySelectorAll('.tex').forEach(function (el) {
    var src = el.textContent;
    try {
      katex.render(src, el, {
        displayMode: el.dataset.display === '1',
        throwOnError: false,
        output: 'htmlAndMathml',
      });
      el.classList.remove('tex');
      el.classList.add('tex-done');
    } catch (e) {
      el.classList.remove('tex');
    }
  });
}
document.addEventListener('DOMContentLoaded', function () { typeset(document); });
document.body && document.body.addEventListener('htmx:load', function (e) { typeset(e.target); });
document.addEventListener('htmx:afterSwap', function (e) { typeset(e.target); });
document.addEventListener('htmx:load', function (e) { typeset(e.target); });

// Keys: digits press the button marked data-key; g / s / , move between screens.
document.addEventListener('keydown', function (e) {
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  var t = e.target, tag = t && t.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
  var b = document.querySelector('button[data-key="' + e.key + '"]');
  if (b && !b.disabled) { e.preventDefault(); b.click(); return; }
  var go = { g: '/', s: '/stats', ',': '/settings' }[e.key];
  if (go && document.querySelector('header.top')) { location.href = go; }
});
