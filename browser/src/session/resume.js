([origin, [left, top], entries]) => {
  // Check the committed document too. The saved address may redirect.
  if (window !== window.top || self.origin !== origin || location.origin !== origin) return;
  try {
    for (const [key, value] of JSON.parse(entries)) sessionStorage.setItem(key, value);
  } catch {
    // Storage may now be disabled. Never report the key or value.
  }
  if (left || top) {
    addEventListener('load', () => {
      scrollTo({left, top, behavior: 'instant'});
    }, {once: true});
  }
}
