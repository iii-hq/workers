function (kind, option) {
  const e = this;
  if (!e.isConnected) return { error: 'the element is no longer in the page' };
  const doc = e.ownerDocument, win = doc.defaultView;
  let r = e.getBoundingClientRect();
  if (r.bottom <= 0 || r.right <= 0 || r.top >= win.innerHeight || r.left >= win.innerWidth) {
    e.scrollIntoView({ block: 'center', inline: 'nearest' });
    r = e.getBoundingClientRect();
  }
  if (kind !== 'click' && kind !== 'type' && kind !== 'select') return {};
  if (e.matches(':disabled') || e.closest('[aria-disabled="true"],[inert]')) return { error: 'the element is disabled' };
  if (typeof e.checkVisibility === 'function' && !e.checkVisibility({ checkVisibilityCSS: true })) return { error: 'the element is hidden' };
  if (kind === 'type' && (e.readOnly || e.getAttribute('aria-readonly') === 'true')) return { error: 'the element is read-only' };
  if (r.width > 0 && r.height > 0) {
    // Hit-test in the element's own tree: the document retargets a hit
    // inside a shadow root to its host, which would read as "covered".
    const root = e.getRootNode();
    const hit = (typeof root.elementFromPoint === 'function' ? root : doc)
      .elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    const own = hit && (e.contains(hit) || hit.contains(e) || [...(e.labels || [])].some((l) => l.contains(hit)));
    if (!own) {
      const what = !hit ? 'nothing (outside the viewport)' : hit.tagName.toLowerCase() + (hit.id ? '#' + hit.id : '') +
        (typeof hit.className === 'string' && hit.className.trim() ? '.' + hit.className.trim().split(/\s+/)[0] : '');
      return { error: 'the element is covered by ' + what };
    }
  }
  if (kind === 'type') {
    e.focus();
    if ((e.tagName === 'INPUT' || e.tagName === 'TEXTAREA') && typeof e.select === 'function') {
      e.select();
      return { replaced: true };
    }
    return {};
  }
  if (kind === 'select') {
    if (e.tagName !== 'SELECT') return { error: 'select needs a <select> element; for a custom dropdown, click it and then click the option' };
    const want = String(option ?? '').trim();
    const enabled = [...e.options].filter((o) => !o.disabled && !o.closest('optgroup[disabled]'));
    const o = enabled.find((o) => o.value === want || o.label.trim() === want) ||
      enabled.find((o) => o.label.trim().toLowerCase() === want.toLowerCase());
    if (!o) return { error: 'no enabled option matches ' + JSON.stringify(want) + '; options: ' + enabled.slice(0, 20).map((o) => o.label.trim()).join(', ') };
    if (e.multiple) o.selected = true; else e.value = o.value;
    e.dispatchEvent(new Event('input', { bubbles: true }));
    e.dispatchEvent(new Event('change', { bubbles: true }));
    return { selected: o.label.trim() };
  }
  return {};
}