// The field that has the focus, seen from inside its page: what it is, what is
// written in it, and the edits of the people who type in it from afar
// (`field.rs`).
//
// One instance per document, in a world of its own that the page cannot see
// (`iii-field`), only while somebody watches the tab. It says its state
// through the `__iiiField` binding whenever that changes, and never the value
// of a password. What a page can name its elements (`document.activeElement`
// is one of `<img name=activeElement>`) is read through the prototypes.
;(() => {
  'use strict'
  if (globalThis.iiiField) {
    globalThis.iiiField.start()
    return
  }

  /** Characters of a label and of a placeholder. */
  const LABEL = 80
  const HINT = 200
  /** A longer text is not mirrored. */
  const LONG = 20_000
  /** Elements looked through for fields, and fields counted. */
  const NODES = 20_000
  const FIELDS = 2_000
  /** Between two looks at a field, at a page without one, and at what stands
   * around a field (its label, its place among the others). */
  const LOOK_MS = 100
  const IDLE_MS = 250
  const AROUND_MS = 1_000
  /** A field that moves says so once it rested this long. */
  const REST_MS = 100

  const getter = (proto, name) => {
    const { get } = Object.getOwnPropertyDescriptor(proto, name)
    return (of) => get.call(of)
  }
  const activeIn = getter(Document.prototype, 'activeElement')
  const formOf = (el) => el.form ?? null
  const elementsOf = getter(HTMLFormElement.prototype, 'elements')
  const attributeOf = (el, name) => Element.prototype.getAttribute.call(el, name)
  const inDocument =
    (name) =>
    (...args) =>
      Document.prototype[name].apply(document, args)
  const command = inDocument('execCommand')
  const treeWalker = inDocument('createTreeWalker')
  const every = inDocument('querySelectorAll')

  // -------------------------------------------------------------------------
  // Finding fields

  /** Closed shadow roots by host, as the worker finds them (`adopt`). */
  const closed = new WeakMap()
  const rootOf = (el) => el.shadowRoot ?? closed.get(el) ?? null

  /** What has the focus, through the shadow roots. */
  const focused = () => {
    let el = activeIn(document)
    for (let root; el && (root = rootOf(el)) && root.activeElement; ) el = root.activeElement
    return el
  }

  const TYPES = new Set(['text', 'search', 'url', 'tel', 'email', 'password', 'number'])
  const isInput = (el) => el instanceof HTMLInputElement
  const isArea = (el) => el instanceof HTMLTextAreaElement
  const isFrame = (el) => el instanceof HTMLIFrameElement
  /** HTML gives these no selection: their whole value is replaced. */
  const isWhole = (el) => isInput(el) && (el.type === 'number' || el.type === 'email')

  /** `text`, `rich`, or null for what takes no letters. */
  const kindOf = (el) => {
    if (!isArea(el) && !(isInput(el) && TYPES.has(el.type))) {
      return el instanceof HTMLElement && el.isContentEditable ? 'rich' : null
    }
    if (el.readOnly || el.matches(':disabled')) return null
    return el.value.length > LONG ? 'rich' : 'text'
  }

  const isShown = (el) => {
    if (!el.checkVisibility({ visibilityProperty: true })) return false
    const { width, height } = el.getBoundingClientRect()
    return width > 1 && height > 1
  }

  /** What is chosen and not typed (a list, a date), while somebody can be
   * asked for it (`ask.js`). */
  let choosable = null

  /** What can be typed in or chosen from, and the frames where there may be
   * more, in the order of the Tab key. `also` is one of them wherever it
   * stands. */
  const stopsWith = (also) => {
    const found = []
    const add = (el) => {
      if (found.length >= FIELDS) return
      if (el === also) {
        found.push(el)
        return
      }
      const rich = el.hasAttribute('contenteditable')
      const isChosen = !!choosable?.is(el)
      if (!(isFrame(el) || isInput(el) || isArea(el) || rich || isChosen)) return
      // Tab stops at what is edited in place, which says -1.
      if (el.tabIndex < 0 && !(rich && !el.hasAttribute('tabindex'))) return
      // Of what is edited in place, its outermost element.
      if (!isFrame(el) && !isChosen && !kindOf(el)) return
      if (el.parentElement?.isContentEditable) return
      if (isShown(el)) found.push(el)
    }
    if (document.getElementsByTagName('*').length > NODES) {
      for (const el of every('input, select, textarea, iframe, [contenteditable]')) add(el)
      if (also && !found.includes(also)) found.push(also)
    } else {
      let seen = 0
      const walk = (root) => {
        const walker = treeWalker(root, NodeFilter.SHOW_ELEMENT)
        for (let el; seen < NODES && (el = walker.nextNode()); seen++) {
          add(el)
          const inside = rootOf(el)
          if (!inside) continue
          watchTypes(inside)
          walk(inside)
        }
      }
      walk(document)
    }
    const turn = (el) => (el.tabIndex > 0 ? el.tabIndex : Infinity)
    return found.sort((a, b) => (turn(a) === turn(b) ? 0 : turn(a) - turn(b)))
  }

  // -------------------------------------------------------------------------
  // Describing one

  /** Words of the page for a line on the screen. */
  const clean = (text, most) => {
    const line = String(text ?? '')
      .slice(0, 1_000)
      .toWellFormed()
      .replace(/[\u061c\u200b\u200e\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g, '')
      .replace(/[\s\p{Cc}]+/gu, ' ')
      .trim()
    return [...line].slice(0, most).join('')
  }

  /** The words of a label, without those of the lists and fields in it. */
  const wordsOf = (label) => {
    const walker = treeWalker(label, NodeFilter.SHOW_TEXT)
    let words = ''
    for (let node; words.length < 300 && (node = walker.nextNode()); ) {
      if (!node.parentElement?.closest('select, textarea, script, style')) words += ` ${node.data}`
    }
    return words
  }

  const labelOf = (el) => {
    const root = el.getRootNode()
    const byId = (id) =>
      root instanceof ShadowRoot
        ? root.getElementById(id)
        : Document.prototype.getElementById.call(document, id)
    const named = (el.getAttribute('aria-labelledby') ?? '').split(/\s+/).filter(Boolean)
    const of = (labels) => labels.map((label) => (label ? wordsOf(label) : '')).join(' ')
    const candidates = [
      () => of(named.slice(0, 4).map(byId)),
      () => el.getAttribute('aria-label'),
      () => of([...(el.labels ?? [])].slice(0, 2)),
      () => el.title,
    ]
    for (const candidate of candidates) {
      const label = clean(candidate(), LABEL)
      if (label) return label
    }
    return ''
  }

  const MODES = {
    text: 'text',
    email: 'email',
    url: 'url',
    tel: 'tel',
    numeric: 'number',
    decimal: 'decimal',
    search: 'search',
    none: 'none',
  }
  const modeOf = (el) => {
    const asked = MODES[(el.getAttribute('inputmode') ?? '').trim().toLowerCase()]
    if (asked) return asked
    if (el.type === 'number') return Number.isInteger(Number(el.step || 1)) ? 'number' : 'decimal'
    return ['email', 'url', 'tel', 'search'].includes(el.type) ? el.type : 'text'
  }

  /** `next` while the form (or, without one, the page) has another field. */
  const actionOf = (el, later) => {
    const hint = el.enterKeyHint
    if (hint === 'previous') return 'next'
    if (hint) return hint
    if (isArea(el) || !isInput(el)) return 'enter'
    if (el.type === 'search' || el.getAttribute('role') === 'searchbox') return 'search'
    const form = formOf(el)
    const formAround = (other) => (isFrame(other) ? other.closest('form') : formOf(other))
    if (later.some((other) => !form || formAround(other) === form)) return 'next'
    return form ? 'go' : 'done'
  }

  /** Fields the site hides: a password stays one while it is shown, also when
   * it was shown before anybody was in it. */
  const secrets = new WeakSet()
  const wereHidden = (changes) => {
    for (const { target, oldValue } of changes) {
      if (oldValue?.toLowerCase() === 'password') secrets.add(target)
    }
  }
  const types = new MutationObserver(wereHidden)
  const watchTypes = (root) =>
    types.observe(root, { attributeFilter: ['type'], attributeOldValue: true, subtree: true })
  const isPassword = (el) =>
    el.type === 'password' ||
    /(^|\s)(current|new)-password(\s|$)/i.test(el.getAttribute('autocomplete') ?? '')
  const isSecret = (el) => {
    // An eye that shows it can give it the focus in the same breath.
    wereHidden(types.takeRecords())
    if (secrets.has(el)) return true
    const hides = () => {
      const { webkitTextSecurity } = getComputedStyle(el)
      return !!webkitTextSecurity && webkitTextSecurity !== 'none'
    }
    if (!isInput(el) || !(isPassword(el) || hides())) return false
    secrets.add(el)
    return true
  }

  const autofillOf = (el, secret) => {
    const tokens = (el.getAttribute('autocomplete') ?? '')
      .toLowerCase()
      .split(/\s+/)
      .filter((token) => /^[a-z0-9-]{1,40}$/.test(token))
      .slice(0, 5)
    if (!secret || tokens.some((token) => /-password$|^one-time-code$/.test(token))) return tokens
    const form = formOf(el)
    const words = form ? [...elementsOf(form)].slice(0, 200).filter(isSecret) : [el]
    // The first of three is the old one, both of two are new.
    const makes = words.length > 2 ? words.indexOf(el) > 0 : words.length === 2
    const about = `${el.name} ${el.id} ${(form && attributeOf(form, 'action')) ?? ''}`
    const news = makes || /new|regist|sign-?_?up|create/i.test(about)
    return [news ? 'new-password' : 'current-password']
  }

  /** Where the page's part of the screen is: its picture is what the visual
   * viewport shows. In a frame, its own viewport (`placeOf`). */
  const onScreen = ([x, y, width, height]) => {
    if (self !== top) return [x, y, width, height]
    const { offsetLeft, offsetTop, scale } = visualViewport
    return [(x - offsetLeft) * scale, (y - offsetTop) * scale, width * scale, height * scale]
  }
  const rectOf = (el) => {
    const { x, y, width, height } = el.getBoundingClientRect()
    return onScreen([x, y, width, height])
  }
  /** Where a frame's own viewport begins, and its scale. */
  const placeOf = (frame) => {
    const { x, y, width } = frame.getBoundingClientRect()
    const scale = frame.offsetWidth ? width / frame.offsetWidth : 1
    const { paddingLeft, paddingTop } = getComputedStyle(frame)
    const left = x + (frame.clientLeft + parseFloat(paddingLeft)) * scale
    const top_ = y + (frame.clientTop + parseFloat(paddingTop)) * scale
    const [sx, sy, sw] = onScreen([left, top_, scale, scale])
    return [sx, sy, sw]
  }

  const originOf = () => {
    try {
      const { host, protocol } = new URL(self.origin)
      return { host, secure: protocol === 'https:' }
    } catch {
      return { host: '', secure: false }
    }
  }

  /** What was written in a field whose `value` is not always that (`12.` in a
   * `number` is `12`, and `1e` is nothing), with what the browser made of it:
   * a `value` that is another than that is the page's own. And the caret of
   * those that have none. */
  const drafts = new WeakMap()
  const carets = new WeakMap()
  const textOf = (el) => {
    const draft = isWhole(el) ? drafts.get(el) : undefined
    const holds = draft && draft.value === el.value && draft.bad === el.validity.badInput
    return holds ? draft.text : el.value
  }
  /** A write that is under way: what the browser made of it, noted before the
   * page's own listeners change it. */
  let making = null
  const onInput = () => {
    if (making) making.value ??= making.el.value
    soon()
  }
  /** Text for a `number`, which has a point where many write a comma: the
   * decimal pad of a phone has the one of its language. `rest`: what stays. */
  const pointed = (text, rest) => {
    if (text === ',') return /[.,]/.test(rest) ? '' : '.'
    const commas = text.split(',').length - 1
    if (!commas) return text
    if (commas === 1 && !text.includes('.')) return text.replace(',', '.')
    return text.replaceAll(',', '')
  }
  const selectionOf = (el, text) => {
    if (!isWhole(el)) return [el.selectionStart ?? text.length, el.selectionEnd ?? text.length]
    const caret = Math.min(carets.get(el) ?? text.length, text.length)
    return [caret, caret]
  }

  /** Numbers for elements, for as long as the document lives. */
  const ids = new WeakMap()
  let lastId = 0
  const idOf = (el) => {
    if (!ids.has(el)) ids.set(el, ++lastId)
    return ids.get(el)
  }

  /** Frames by number, for `step` and `element`. */
  const named = new Map()

  /** What stands around `now`, looked at now and then. A frame in a form (the
   * card of a payment) counts as one field of it until somebody is in it. */
  let around = null
  const lookAround = (el) => {
    const time = performance.now()
    if (around?.el === el && time - around.time < AROUND_MS) return around
    const fields = []
    let before = 0
    const stops = stopsWith(el)
    for (const stop of stops) {
      if (stop === el) before = fields.length
      if (!isFrame(stop) || (stop !== el && stop.closest('form'))) fields.push(stop)
    }
    around = { el, time, before, count: fields.length, later: stops.at(-1) !== el }
    if (isFrame(el)) return around
    const secret = isSecret(el)
    return Object.assign(around, {
      label: labelOf(el),
      placeholder: clean(el.placeholder ?? el.getAttribute('aria-placeholder'), HINT),
      mode: modeOf(el),
      action: actionOf(el, fields.slice(before + 1)),
      autofill: autofillOf(el, secret),
    })
  }

  /** The rect said last, and the one seen last, since when. */
  let place = null
  const restingRect = (el) => {
    const rect = rectOf(el)
    const time = performance.now()
    const far = (a, b, px) => a.some((side, i) => Math.abs(side - b[i]) > px)
    if (place?.el !== el) place = { el, said: rect, seen: rect, since: time }
    else if (far(rect, place.seen, 0.5)) Object.assign(place, { seen: rect, since: time })
    else if (far(rect, place.said, 2) && time - place.since >= REST_MS) place.said = rect
    return place.said.map((side) => Math.round(side * 10) / 10)
  }

  /** Times the field was clicked: one that had the focus already, too. */
  let clicks = 0

  const describe = (el, kind) => {
    const text = kind === 'text' ? textOf(el) : null
    const plain = isInput(el) || isArea(el)
    const secret = isSecret(el)
    const { label, placeholder, mode, action, autofill, before, count } = lookAround(el)
    const guesses = !secret && !['email', 'url', 'tel', 'number'].includes(el.type)
    const correct = guesses && el.spellcheck && el.getAttribute('autocorrect') !== 'off'
    const capitals = { off: 'none', on: 'sentences', '': guesses ? 'sentences' : 'none' }
    return {
      id: idOf(el),
      kind,
      mode,
      action,
      autofill,
      label,
      placeholder,
      index: before + 1,
      count,
      value: text === null || secret ? null : text.toWellFormed(),
      selection: text === null ? null : selectionOf(el, text),
      length: text === null ? null : text.length,
      secret,
      multiline: !isInput(el),
      max: plain && el.maxLength >= 0 ? el.maxLength : null,
      correct,
      capitalize: capitals[el.autocapitalize] ?? el.autocapitalize,
      rect: restingRect(el),
      site: originOf().host,
      clicks,
    }
  }

  // -------------------------------------------------------------------------
  // Saying it

  const hosts = new WeakSet()
  /** A field, the frame that has the focus, or null. An element that has the
   * focus for something in it that cannot be seen from here may be the host of
   * a closed shadow root: the worker looks, once. */
  const stateNow = () => {
    const el = focused()
    if (!el) return null
    if (isFrame(el)) {
      const { before, count, later } = lookAround(el)
      named.set(idOf(el), new WeakRef(el))
      return { frame: idOf(el), place: placeOf(el), before, count, later }
    }
    const kind = kindOf(el)
    if (kind) return describe(el, kind)
    const alone = el.matches('a, button, input, select, textarea, summary, [tabindex], body, html')
    if (!alone && !rootOf(el) && !hosts.has(el)) {
      hosts.add(el)
      return { host: idOf(el) }
    }
    return null
  }

  let on = false
  let timer = 0
  let seq = 0
  let said = 'null'
  let last = null
  let field = null
  /** By field: its text at the states said (`texts`, only where it changed),
   * and as each viewer has it (`ghosts`), with the state of the page's that
   * began from. */
  const written = new WeakMap()
  const writtenIn = (el) => {
    if (!written.has(el)) written.set(el, { texts: [], ghosts: new Map() })
    return written.get(el)
  }

  /** The state, numbered: true when it is another than the last. */
  const look = () => {
    let state = null
    try {
      state = stateNow()
    } catch {
      // A page can take an element away, or change what it is, at any time.
    }
    field = state?.kind ? focused() : null
    const saying = JSON.stringify(state)
    if (saying === said) return false
    said = saying
    last = state
    seq++
    if (state?.kind === 'text') {
      const { texts } = writtenIn(field)
      const text = textOf(field)
      if (texts.at(-1)?.text !== text) texts.push({ seq, text })
      if (texts.length > 64) texts.shift()
    }
    return true
  }
  const answer = () => ({ seq, state: last })
  const say = () => {
    if (!on) return
    if (look()) globalThis.__iiiField?.(JSON.stringify(answer()))
    clearTimeout(timer)
    timer = setTimeout(say, last ? LOOK_MS : IDLE_MS)
  }
  /** Once the page has had its say about an event. */
  const soon = () => {
    clearTimeout(timer)
    timer = setTimeout(say, 0)
  }

  const onClick = (event) => {
    if (!event.isTrusted || !field || !event.composedPath().includes(field)) return
    clicks++
    soon()
  }
  const listeners = [
    ['focusin', say],
    ['focusout', soon],
    ['blur', soon],
    ['input', onInput],
    ['selectionchange', soon],
    ['click', onClick],
  ]

  // -------------------------------------------------------------------------
  // Edits

  /** A place in `from` as the same place in `to`: what a page made of a text
   * (the spaces of a card number) while somebody typed on in it. */
  const placeIn = (from, to, at) => {
    if (from === to) return at
    // Not where that makes another length of it, as of `İ`.
    const [a, b] = [from, to].map((text) => {
      const low = text.toLowerCase()
      return low.length === text.length ? low : text
    })
    let head = 0
    while (head < a.length && head < b.length && a[head] === b[head]) head++
    if (at <= head) return at
    let tail = 0
    while (tail < a.length - head && tail < b.length - head && a.at(-1 - tail) === b.at(-1 - tail)) {
      tail++
    }
    if (at >= from.length - tail) return to.length - (from.length - at)
    let place = head
    for (let i = head; i < at; i++) {
      const found = b.indexOf(a[i], place)
      if (found >= 0 && found < b.length - tail) place = found + 1
    }
    return place
  }

  /** Letters in place of a stretch, as a keyboard of a phone writes them: the
   * site hears a key without a name, `beforeinput`, `input` and the key's end.
   * False when it moved the focus before they were there. */
  const write = (el, from, to, text) => {
    const key = (type, on_) =>
      on_?.dispatchEvent(
        new KeyboardEvent(type, {
          key: 'Unidentified',
          keyCode: 229,
          bubbles: true,
          cancelable: true,
          composed: true,
        }),
      )
    key('keydown', el)
    if (focused() !== el) return false
    if (isWhole(el)) {
      const now = textOf(el)
      const [head, tail] = [now.slice(0, from), now.slice(to)]
      if (el.type === 'number') text = pointed(text, head + tail)
      // As much as there is room for: nothing that stands there makes any.
      const room = el.type === 'email' && el.maxLength >= 0 ? el.maxLength - (head + tail).length : Infinity
      // Never half of an emoji.
      if (text.length > room) text = text.slice(0, Math.max(0, room)).replace(/[\ud800-\udbff]$/, '')
      carets.set(el, from + text.length)
      text = head + text + tail
      making = { el }
      el.select()
    } else {
      el.setSelectionRange(from, to)
    }
    const goes = el.dispatchEvent(
      new InputEvent('beforeinput', {
        inputType: text ? 'insertText' : 'deleteContentBackward',
        data: text || null,
        bubbles: true,
        cancelable: true,
        composed: true,
      }),
    )
    // One that the page calls off it may write by itself.
    const taken = !goes || focused() === el
    if (goes && taken) {
      command(text ? 'insertText' : 'delete', false, text)
      if (making) {
        const { value = el.value } = making
        drafts.set(el, { text, value, bad: el.validity.badInput })
      }
    }
    making = null
    key('keyup', focused())
    return taken
  }

  /** Applies a viewer's edits, in order, to the field they are for: `from`,
   * `to` and `select` are places in the text as that viewer has it. That is
   * the text of state `base` for the first edit made on it, and for those that
   * follow with the same `rev` what the ones before them left. Those for a
   * field that is not there any more are refused. */
  const edit = ({ id, viewer, edits }) => {
    const refused = []
    /** One without a number has none to be told by. */
    const refuse = (n) => Number.isInteger(n) && refused.push(n)
    const el = focused()
    const there = () => el && focused() === el && ids.get(el) === id && kindOf(el)
    if (there() && el !== field) look()
    const { texts, ghosts } = el ? writtenIn(el) : {}
    const make = ({ rev, base, from, to, text, select }) => {
      if (!there() || !(isInput(el) || isArea(el))) return false
      const now = textOf(el)
      const ghost = ghosts.get(viewer)
      const heard = () => (base === null ? null : texts.findLast(({ seq }) => seq <= base))
      const had = ghost?.rev === rev ? ghost.text : (heard()?.text ?? ghost?.text ?? now)
      const at = (place) => placeIn(had, now, Math.min(place, had.length))
      if (select) {
        const [a, b] = select.map(at)
        if (isWhole(el)) carets.set(el, b)
        else el.setSelectionRange(Math.min(a, b), Math.max(a, b))
        ghosts.set(viewer, { rev, text: had })
        return true
      }
      const [a, b] = [Math.min(from, to), Math.max(from, to)]
      if ((a !== b || text) && !write(el, at(a), at(b), text)) return false
      ghosts.set(viewer, { rev, text: had.slice(0, a) + text + had.slice(b) })
      return true
    }
    for (const one of edits) {
      try {
        if (!make(one)) refuse(one.n)
      } catch {
        // The page made another thing of it on the way: a date has no caret.
        making = null
        refuse(one.n)
      }
    }
    look()
    return { refused, ...answer() }
  }

  // -------------------------------------------------------------------------
  // From one field to the next

  const enter = (el) => {
    el.focus()
    if (focused() !== el) return false
    if (choosable?.is(el)) {
      choosable.open(el)
    } else if (isInput(el) || isArea(el)) {
      const { length } = el.value
      carets.delete(el)
      if (!isWhole(el)) el.setSelectionRange(length, length)
    } else {
      const selection = getSelection()
      selection.selectAllChildren(el)
      selection.collapseToEnd()
    }
    return true
  }

  /** The next (1) or previous (-1) field, from where the focus is, from the
   * document's edge, or from a frame that had none; `0` leaves the field.
   * `moved`, or the `frame` that comes next, or neither at the end. */
  const step = ({ way, edge = false, frame = null }) => {
    const from = frame ? named.get(frame)?.deref() : edge ? null : focused()
    if (way === 0) {
      from?.blur()
      look()
      return { moved: true, ...answer() }
    }
    const stops = stopsWith(from)
    let at = from ? stops.indexOf(from) : -1
    if (at < 0 && way < 0) at = stops.length
    for (at += way; at >= 0 && at < stops.length; at += way) {
      const el = stops[at]
      if (isFrame(el)) {
        named.set(idOf(el), new WeakRef(el))
        return { frame: idOf(el), ...answer() }
      }
      if (enter(el)) {
        look()
        return { moved: true, ...answer() }
      }
    }
    return answer()
  }

  // -------------------------------------------------------------------------

  globalThis.iiiField = {
    start() {
      if (on) return
      on = true
      // Said anew to whoever listens now.
      said = ''
      watchTypes(document)
      for (const [type, listener] of listeners) {
        addEventListener(type, listener, { capture: true, passive: true })
      }
      say()
    },
    stop() {
      on = false
      clearTimeout(timer)
      wereHidden(types.takeRecords())
      types.disconnect()
      for (const el of every('input[type=password]')) secrets.add(el)
      for (const [type, listener] of listeners) {
        removeEventListener(type, listener, { capture: true })
      }
    },
    look() {
      look()
      return answer()
    },
    edit,
    step,
    /** The page has another size: its field stays in view, as on a phone. */
    reveal() {
      if (!field) return
      const el = field
      // How much of it can be seen, through the frames around this one too.
      const sight = new IntersectionObserver(([{ boundingClientRect: all, intersectionRect: seen }]) => {
        sight.disconnect()
        const cut = all.height - seen.height > 1
        if (!cut && all.width - seen.width <= 1) return
        const block = cut && isInput(el) ? 'center' : 'nearest'
        el.scrollIntoView({ block, inline: 'nearest', behavior: 'instant' })
      })
      sight.observe(el)
    },
    /** What has the focus, or the frame of a number, for the worker to ask
     * Chromium about. */
    element: (id) => named.get(id)?.deref() ?? focused(),
    adopt(host, root) {
      closed.set(host, root)
      watchTypes(root)
      soon()
    },
    choosing(how) {
      choosable = how
      around = null
    },
    tools: { clean, isInput, isSecret, labelOf, originOf, rectOf },
  }
  globalThis.iiiField.start()
})()
