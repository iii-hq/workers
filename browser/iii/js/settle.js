new Promise((resolve) => {
  const a = document.activeElement;
  const combo = TYPED_HERE && !!a && a.getAttribute('role') === 'combobox';
  let frames = 0, done = false;
  const finish = () => { if (!done) { done = true; resolve(true); } };
  setTimeout(finish, combo ? 200 : 50);
  const options = () => {
    const ids = (a.getAttribute('aria-controls') || a.getAttribute('aria-owns') || '').split(/\s+/).filter(Boolean);
    const roots = ids.length ? ids.map((id) => document.getElementById(id)).filter(Boolean) : [document];
    return roots.flatMap((root) => [...root.querySelectorAll('[role="option"]')]).some((o) => {
      const r = o.getBoundingClientRect();
      return r.width && r.height && r.bottom > 0 && r.top < innerHeight && o.checkVisibility({ checkVisibilityCSS: true });
    });
  };
  const tick = () => {
    if (done) return;
    if (++frames >= 2 && (!combo || options())) finish(); else requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
})