(() => {
  const z = document.documentElement.style.zoom;
  const n = z === '' ? 1 : parseFloat(z);
  return Number.isFinite(n) && n > 0 ? Math.round(n * 100) : 100;
})()
