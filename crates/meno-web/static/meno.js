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

// A form with data-confirm asks first (the page sends no inline scripts, so the
// Content-Security-Policy can forbid them). With data-confirm-if="field=value" it
// asks only when that field has that value.
document.addEventListener('submit', function (e) {
  var f = e.target;
  if (!f || !f.dataset || !f.dataset.confirm) return;
  var when = f.dataset.confirmIf;
  if (when) {
    var kv = when.split('=');
    var el = f.elements[kv[0]];
    if (!el || el.value !== kv[1]) return;
  }
  if (!window.confirm(f.dataset.confirm)) { e.preventDefault(); e.stopPropagation(); }
}, true);

// Work goes on in the background (reading notes, writing questions). While
// something is running, say so and ask again until it stops, then reload so the
// page shows what happened. Image notes waiting for a check get a link. Study
// pages have their own updating and are left alone.
(function () {
  if (!document.querySelector('header.top')) return;
  if (document.getElementById('run') || document.getElementById('results')) return;
  var main = document.querySelector('main');
  if (!main) return;
  var bar = document.createElement('div');
  bar.className = 'notice';
  bar.hidden = true;
  bar.setAttribute('role', 'status');
  main.insertBefore(bar, main.firstChild);
  function say(text, href) {
    bar.textContent = '';
    if (href) {
      var a = document.createElement('a');
      a.href = href;
      a.textContent = text;
      bar.appendChild(a);
    } else {
      bar.textContent = text;
    }
    bar.hidden = false;
  }
  function poll(wasBusy) {
    fetch('/status', { credentials: 'same-origin' })
      .then(function (r) { return r.json(); })
      .then(function (s) {
        if (s.busy) {
          say('Working in the background…');
          setTimeout(function () { poll(true); }, 2000);
        } else if (wasBusy) {
          location.reload();
        } else if (s.review && location.pathname !== '/notes/review') {
          say('Some image notes are waiting for you to check them.', '/notes/review');
        } else {
          bar.hidden = true;
        }
      })
      .catch(function () {});
  }
  poll(false);
})();

// A file box with several files says only "3 files": list their names too.
document.addEventListener('change', function (e) {
  var input = e.target;
  if (!input || input.type !== 'file' || !input.multiple) return;
  var list = input.form && input.form.querySelector('ul.chosen');
  if (!list) {
    list = document.createElement('ul');
    list.className = 'chosen dim';
    input.parentNode.insertAdjacentElement('afterend', list);
  }
  list.textContent = '';
  Array.prototype.forEach.call(input.files, function (f) {
    var li = document.createElement('li');
    li.textContent = f.name;
    list.appendChild(li);
  });
});
