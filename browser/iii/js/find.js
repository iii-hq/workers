(() => {
  const q = QUERY_HERE;
  const action = ACTION_HERE;
  const cs = CASE_HERE;
  const S = window.__iiiFind || (window.__iiiFind = { query: '', cs: false, ranges: [], index: -1 });
  const clear = () => {
    try { CSS.highlights.delete('iii-find'); CSS.highlights.delete('iii-find-current'); } catch (e) {}
    S.ranges = []; S.index = -1; S.query = '';
  };
  // next / previous with no query step through the saved search.
  const effective = q !== '' ? q : (action === 'next' || action === 'previous' ? S.query : '');
  if (action === 'close' || effective === '') { clear(); return { count: 0, index: 0 }; }
  const query = effective;
  if (!document.getElementById('iii-find-style')) {
    const st = document.createElement('style');
    st.id = 'iii-find-style';
    st.textContent = '::highlight(iii-find){background:#ffe066;color:#111}::highlight(iii-find-current){background:#ff9b00;color:#111}';
    (document.head || document.documentElement).appendChild(st);
  }
  if (action === 'search' || S.query !== query || S.cs !== cs) {
    S.ranges = []; S.query = query; S.cs = cs;
    const root = document.body || document.documentElement;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: (n) => {
        const p = n.parentElement;
        if (!p) return NodeFilter.FILTER_REJECT;
        const tag = p.tagName;
        if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'TEMPLATE') return NodeFilter.FILTER_REJECT;
        if (p.id && p.id.startsWith('iii-')) return NodeFilter.FILTER_REJECT;
        if (typeof p.checkVisibility === 'function' && !p.checkVisibility()) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      },
    });
    const needle = cs ? query : query.toLowerCase();
    let n;
    while ((n = walker.nextNode())) {
      const text = cs ? n.data : n.data.toLowerCase();
      let i = text.indexOf(needle);
      while (i >= 0) {
        const r = new Range();
        r.setStart(n, i);
        r.setEnd(n, i + query.length);
        S.ranges.push(r);
        i = text.indexOf(needle, i + query.length);
      }
    }
    S.index = S.ranges.length ? 0 : -1;
  } else if (S.ranges.length) {
    const len = S.ranges.length;
    S.index = action === 'previous' ? (S.index - 1 + len) % len : (S.index + 1) % len;
  }
  try {
    CSS.highlights.set('iii-find', new Highlight(...S.ranges));
    if (S.index >= 0) CSS.highlights.set('iii-find-current', new Highlight(S.ranges[S.index]));
    else CSS.highlights.delete('iii-find-current');
  } catch (e) {}
  if (S.index >= 0) {
    const el = S.ranges[S.index].startContainer.parentElement;
    if (el) el.scrollIntoView({ block: 'center', inline: 'nearest' });
  }
  return { count: S.ranges.length, index: S.index + 1, query: S.query };
})()