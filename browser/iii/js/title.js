(() => {
  if (window.top !== window) return;
  const report = globalThis.__iiiTitle;
  if (typeof report !== 'function') return;
  const reportIcon = globalThis.__iiiIcon;
  let last;
  let lastIcon;
  const iconHref = () => {
    const links = [...document.querySelectorAll('link[rel~="icon" i]')].filter((l) => l.href);
    const size = (l) => {
      const m = /(\d+)x\d+/.exec(l.getAttribute('sizes') || '');
      return m ? Math.abs(Number(m[1]) - 32) : 16;
    };
    const svg = links.find((l) => /svg/i.test(l.type) || /\.svg(\?|$)/i.test(l.href));
    const best = svg || links.sort((a, b) => size(a) - size(b))[0];
    if (best) return best.href;
    return /^https?:$/.test(location.protocol) ? location.origin + '/favicon.ico' : '';
  };
  const sendIcon = () => {
    if (typeof reportIcon !== 'function') return;
    const href = iconHref();
    if (href === lastIcon) return;
    lastIcon = href;
    if (!href || href.startsWith('data:')) {
      reportIcon(href.length <= 24000 ? href : '');
      return;
    }
    const current = () => href === lastIcon;
    fetch(href, { credentials: 'include' })
      .then((res) => {
        const type = res.headers.get('content-type') || 'image/';
        return res.ok && /^image\//i.test(type) ? res.blob() : null;
      })
      .then((blob) => {
        if (!current()) return;
        if (!blob) return reportIcon('');
        if (blob.size > 16384) return reportIcon('');
        const reader = new FileReader();
        reader.onload = () => current() && reportIcon(String(reader.result));
        reader.onerror = () => current() && reportIcon('');
        reader.readAsDataURL(blob);
      })
      .catch(() => current() && reportIcon(''));
  };
  const send = () => {
    sendIcon();
    const title = document.title;
    if (title === last) return;
    last = title;
    report(title);
  };
  const arm = () => {
    send();
    if (document.head) {
      new MutationObserver(send).observe(document.head, {
        subtree: true,
        childList: true,
        characterData: true,
      });
    }
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', arm, { once: true });
  } else {
    arm();
  }
})()