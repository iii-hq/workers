// Runs in a separate world in each document, before the site's scripts.
(() => {
  const edited = new Set();
  const hiddenEditors = new WeakSet();
  const hasText = (field) => {
    if (!field.isConnected) return false;
    if (hiddenEditors.has(field)) return true;
    if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement)
      return field.value !== '';
    return field.textContent !== '';
  };
  const edit = (event) => {
    if (!event.isTrusted) return;
    const field = event.composedPath()[0];
    if (!(field instanceof HTMLElement)) return;
    if (field.isContentEditable || field instanceof HTMLTextAreaElement ||
        (field instanceof HTMLInputElement &&
         !['button', 'checkbox', 'color', 'radio', 'range', 'reset', 'submit'].includes(field.type))) {
      for (const old of edited) if (!old.isConnected) edited.delete(old);
      edited.add(field);
    } else if (event instanceof InputEvent && event.inputType.startsWith('insert')) {
      // A closed shadow root reports the host, hiding even whether the
      // field was later emptied. Keep it while the host is on the page.
      hiddenEditors.add(field);
      edited.add(field);
    }
  };
  // Input.insertText is trusted even when nobody clicked. Editors can handle
  // beforeinput themselves and suppress the subsequent input event.
  addEventListener('beforeinput', edit, true);
  addEventListener('input', edit, true);

  globalThis.canSleep = () => {
    // 'interactive' is enough: a page whose last picture never comes stays there.
    if (document.readyState === 'loading' || location.protocol === 'blob:') return false;
    for (const field of edited) if (hasText(field)) return false;
    const roots = [document];
    for (const root of roots) {
      for (const node of root.querySelectorAll('*')) {
        if (node.shadowRoot) roots.push(node.shadowRoot);
        if (node instanceof HTMLMediaElement && !node.paused && !node.ended &&
            !node.muted && node.volume > 0) return false;
        if (node instanceof HTMLInputElement && node.files?.length) return false;
      }
    }
    // An inaccessible frame can't vouch for its editors. Let the probe fail.
    for (let i = 0; i < frames.length; i++) if (!frames[i].canSleep()) return false;

    const leaving = document.createEvent('BeforeUnloadEvent');
    leaving.initEvent('beforeunload', false, true);
    dispatchEvent(leaving);
    return !leaving.defaultPrevented && leaving.returnValue === '';
  };

  globalThis.prepareSleep = (remember, maxStorageBytes) => {
    if (!canSleep()) return null;
    if (!remember) return true;
    // No shared 'null' origin for local or opaque documents.
    if (!['http:', 'https:'].includes(location.protocol)) {
      if (scrollX || scrollY || (location.protocol === 'file:' && sessionStorage.length)) return null;
      return true;
    }
    if (self.origin !== location.origin) return null;
    if (!scrollX && !scrollY && !sessionStorage.length) return true;
    const entries = [];
    const encoder = new TextEncoder();
    let bytes = 2; // enclosing brackets
    for (let i = 0; i < sessionStorage.length; i++) {
      const key = sessionStorage.key(i);
      const value = sessionStorage.getItem(key);
      if (key.length + value.length > maxStorageBytes - bytes) return 'too much';
      const pair = JSON.stringify([key, value]);
      bytes += encoder.encode(pair).length + (i ? 1 : 0);
      if (bytes > maxStorageBytes) return 'too much';
      entries.push(pair);
    }
    return {origin: self.origin, scroll: [scrollX, scrollY], entries: '[' + entries.join(',') + ']'};
  };
})();
