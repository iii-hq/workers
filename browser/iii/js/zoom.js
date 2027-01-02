((level) => {
  const root = document.documentElement;
  if (window.__iiiZoomOriginal === undefined) {
    window.__iiiZoomOriginal = root.style.zoom || '';
  }
  root.style.zoom = level === 100 ? window.__iiiZoomOriginal : String(level / 100);
  return level;
})(LEVEL_HERE)
