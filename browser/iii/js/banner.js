(() => {
  const id = ID_HERE;
  if (document.getElementById('iii-handoff-' + id)) return;
  const bar = document.createElement('div');
  bar.id = 'iii-handoff-' + id;
  bar.setAttribute('role', 'dialog');
  bar.setAttribute('aria-label', 'Action needed');
  bar.style.cssText = 'position:fixed;top:0;left:0;right:0;z-index:2147483647;'
    + 'background:#1f2937;color:#f9fafb;font:14px system-ui,sans-serif;'
    + 'padding:12px 16px;display:flex;gap:12px;align-items:center;'
    + 'box-shadow:0 2px 8px rgba(0,0,0,.3)';
  const msg = document.createElement('span');
  msg.style.flex = '1';
  msg.textContent = 'Action needed: ' + WORDS_HERE;
  const btn = document.createElement('button');
  btn.textContent = LABEL_HERE;
  btn.style.cssText = 'background:#10b981;color:#04231a;border:0;border-radius:6px;'
    + 'padding:8px 16px;font-weight:600;cursor:pointer';
  btn.addEventListener('click', () => {
    const done = window['__iiiHandoffDone'];
    if (typeof done === 'function') done(id);
    bar.remove();
  });
  bar.appendChild(msg);
  bar.appendChild(btn);
  (document.body || document.documentElement).appendChild(bar);
})()