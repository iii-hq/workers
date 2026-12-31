// Whether what somebody wrote or chose may be in the name of an element: a
// function of the element, and of whether it is a field, whose own text is no name
// of it. It goes through all that a name can be made of, in sight or not, which is
// more than any one is: what is in the element, what is put in its slots, its
// labels, what `aria-labelledby` and `aria-owns` point at, and the same of each of
// these. A page can't look into a closed shadow root: that is for Chromium's own
// tree (`../snapshot.rs`).
(() => {
  // `contenteditable=false` is what can't be edited in an editor, which may be out
  // of sight. The style also tells of an editor without the attribute
  // (`EditContext`, `designMode`), and to an SVG.
  const isEditor = (e) =>
    e.isContentEditable ||
    e.hasAttribute('contenteditable') ||
    /write/.test(getComputedStyle(e).webkitUserModify);
  // As it is shown, not as it is written in the document.
  const inEditor = (e) => {
    for (; e; e = e.assignedSlot ?? e.parentElement ?? e.getRootNode().host)
      if (e.nodeType === 1 && isEditor(e)) return true;
    return false;
  };
  const isChosen = (e) =>
    e.matches(
      'textarea,select,[aria-haspopup=listbox i],input:not([type=button],[type=submit],' +
        '[type=reset],[type=image],[type=checkbox],[type=radio],[type=file],[type=hidden]),' +
        ['textbox', 'searchbox', 'combobox', 'spinbutton', 'listbox', 'slider']
          .map((role) => `[role~=${role} i]`)
          .join(','),
    );
  const pointed = (e, attribute, elements) =>
    e[elements] ??
    (e.getAttribute(attribute) ?? '')
      .split(/\s+/)
      .map((id) => id && e.getRootNode().getElementById?.(id))
      .filter(Boolean);
  const labels = (e) => [
    ...pointed(e, 'aria-labelledby', 'ariaLabelledByElements'),
    ...(e.labels ?? []),
  ];
  return (on, isField) => {
    if (!isField && inEditor(on)) return true;
    if (on.nodeType !== 1) return false;
    // Those that are added on the way are gone through, too.
    const parts = new Set(isField ? labels(on) : [on]);
    if (isField && [...parts].some((label) => on.contains(label) || inEditor(label))) return true;
    for (const part of parts) {
      if (isField && part === on) continue;
      if (parts.size > 500 || isEditor(part) || isChosen(part)) return true;
      const elsewhere = [...labels(part), ...pointed(part, 'aria-owns', 'ariaOwnsElements')];
      if (elsewhere.some(inEditor)) return true;
      for (const more of [
        elsewhere,
        part.children,
        part.shadowRoot?.children ?? [],
        part.assignedElements?.() ?? [],
      ])
        for (const e of more) parts.add(e);
    }
    return false;
  };
})()
