// What a person chooses and does not type, seen from inside its page: a list,
// a date, a colour or files. The browser draws the first three in windows of
// its own, which the picture of the page does not have, so they are asked of
// those who watch instead (`ask.rs`).
//
// Runs beside `field.js`, in the same world, only while somebody who can
// answer is there. One thing is asked at a time, as the browser does: the next
// one takes its place. It says what is asked through the `__iiiField` binding.
;(() => {
  'use strict'
  if (globalThis.iiiAsk) {
    globalThis.iiiAsk.start()
    return
  }
  const { clean, isInput, isSecret, labelOf, originOf, rectOf } = globalThis.iiiField.tools

  /** Options of a list, the characters of one, and of all of them. */
  const OPTIONS = 5_000
  const OPTION = 200
  const LETTERS = 300_000
  /** Between two looks at what is asked about. */
  const LOOK_MS = 250
  /** A finger that moved no more and stayed no longer tapped. */
  const SLOP = 15
  const TAP_MS = 500
  const DATES = new Set(['date', 'time', 'datetime-local', 'month', 'week'])

  const getter = (proto, name) => {
    const { get } = Object.getOwnPropertyDescriptor(proto, name)
    return (of) => get.call(of)
  }
  const optionsOf = getter(HTMLSelectElement.prototype, 'options')

  // -------------------------------------------------------------------------
  // What it is

  /** A list with `appearance: base-select` is drawn in the page itself. */
  const isDrawn = (el) =>
    ['', '::picker(select)'].every((part) => {
      const { appearance } = getComputedStyle(el, part || null)
      return appearance === 'base-select'
    })

  /** `list`, `date`, `color`, or null for what the page itself takes. */
  const kindOf = (el) => {
    if (el instanceof HTMLSelectElement) {
      const inPage = el.size > 1 && !el.multiple
      return inPage || el.matches(':disabled') || isDrawn(el) ? null : 'list'
    }
    if (!isInput(el) || el.readOnly || el.matches(':disabled')) return null
    if (DATES.has(el.type)) return 'date'
    return el.type === 'color' ? 'color' : null
  }

  /** Numbers for the options of a list, as long as they live: a page may draw
   * its list anew under an answer that is on its way, and an option that moves
   * to another list gets a number of that one. */
  const lists = new WeakMap()
  const numbersOf = (list) => {
    if (!lists.has(list)) lists.set(list, { next: 0, of: new WeakMap() })
    return lists.get(list)
  }
  const numberOf = (list, option) => {
    const numbers = numbersOf(list)
    if (!numbers.of.has(option)) numbers.of.set(option, numbers.next++)
    return numbers.of.get(option)
  }

  /** What a person reads of an option. */
  const wordsOf = (option) => {
    const group = option.closest('optgroup')
    const text = clean(option.label, OPTION)
    return group ? { text, group: clean(group.label, OPTION) } : { text }
  }
  /** What an option is known by once its page has drawn it anew: its words, its
   * group, and which it is of how many such, hidden ones too. */
  const namesOf = (el) => {
    const alike = new Map()
    const places = [...optionsOf(el)].map((option) => {
      const { text, group = '' } = wordsOf(option)
      const name = `${group}\n${text}`
      const nth = alike.get(name) ?? 0
      alike.set(name, nth + 1)
      return [option, name, nth]
    })
    return new Map(
      places.map(([option, name, nth]) => [option, `${nth}/${alike.get(name)}\n${name}`]),
    )
  }

  const listOf = (el) => {
    const offered = new Map()
    const options = []
    const names = namesOf(el)
    let letters = 0
    const add = (option) => {
      const number = numberOf(el, option)
      if (offered.has(number)) return
      if (option.hidden || getComputedStyle(option).display === 'none') return
      const group = option.closest('optgroup')
      const one = { i: number, ...wordsOf(option) }
      if (option.disabled || group?.disabled) one.disabled = true
      if (option.selected) one.selected = true
      letters += one.text.length + (one.group?.length ?? 0)
      offered.set(number, { option: new WeakRef(option), name: names.get(option) })
      options.push(one)
    }
    // What is chosen is there, however long the list.
    const chosen = [...el.selectedOptions].slice(0, OPTIONS / 10)
    let most = OPTIONS - chosen.length
    for (const option of optionsOf(el)) {
      if (most-- <= 0 || letters > LETTERS) break
      add(option)
    }
    for (const option of chosen) add(option)
    return { offered, options }
  }

  const suggestionsOf = (el) =>
    [...(el.list?.querySelectorAll('option') ?? [])]
      .slice(0, 64)
      .map((option) => option.value.trim().toLowerCase())
      .filter((colour) => /^#[0-9a-f]{6}$/.test(colour))

  const filesOf = (el) => {
    const capture = el.getAttribute('capture')?.trim().toLowerCase()
    return {
      accept: el.accept
        .split(',')
        .map((type) => clean(type, 100))
        .filter(Boolean)
        .slice(0, 50),
      multiple: el.multiple || el.webkitdirectory,
      folder: el.webkitdirectory,
      ...(capture === undefined ? {} : { capture: capture === 'user' ? 'user' : 'environment' }),
    }
  }

  // -------------------------------------------------------------------------
  // Asking

  let on = false
  let count = 0
  /** What is asked now: `n`, its `el` and `kind`, the options offered. */
  let asked = null
  let said = 'null'
  let timer = 0
  let changed = false
  /** A list that a page fills once it is opened, or whose options it changes. */
  const watcher = new MutationObserver(() => {
    changed = true
  })

  const describe = () => {
    const { el, kind, n } = asked
    const { host, secure } = originOf()
    const rect = rectOf(el).map((side) => Math.round(side * 10) / 10)
    const about = { n, kind, label: labelOf(el), site: host, secure, rect: rect[2] ? rect : null }
    if (kind === 'list') {
      const { offered, options } = listOf(el)
      // An answer may be to the list as it was a moment ago.
      for (const [number, one] of asked.offered) {
        if (offered.size < OPTIONS * 2 && !offered.has(number)) offered.set(number, one)
      }
      asked.offered = offered
      return { ...about, multiple: el.multiple, options }
    }
    // What a field hides stays in its page, whatever became of the field.
    const value = kind === 'file' || isSecret(el) ? '' : el.value
    if (kind === 'date') {
      const { type, min, max, step } = el
      return { ...about, type, value, min, max, step }
    }
    if (kind === 'color') return { ...about, value, suggestions: suggestionsOf(el) }
    return { ...about, ...filesOf(el) }
  }

  const say = (state) => {
    const saying = JSON.stringify(state)
    if (saying === said) return
    said = saying
    globalThis.__iiiField?.(`{"asks":${saying}}`)
  }

  const close = () => {
    clearTimeout(timer)
    watcher.disconnect()
    asked = null
    say(null)
  }

  /** While something is asked: whether it still stands, and as it is now. */
  const look = () => {
    clearTimeout(timer)
    if (!asked) return
    const { el, kind, place } = asked
    // A page often keeps the field of its files, and that of a colour, unseen.
    const stands = kind === 'file' || (el.isConnected && kindOf(el) === kind)
    if (!stands || (kind === 'list' && !el.checkVisibility())) {
      close()
      return
    }
    const rect = String(rectOf(el).map(Math.round))
    if (changed || rect !== place) {
      changed = false
      asked.place = rect
      say(describe())
    }
    timer = setTimeout(look, LOOK_MS)
  }

  const open = (el, kind) => {
    watcher.disconnect()
    asked = { n: ++count, el, kind, offered: new Map(), place: '' }
    if (kind === 'list') {
      watcher.observe(el, { childList: true, subtree: true, attributes: true, characterData: true })
    }
    changed = true
  }

  // -------------------------------------------------------------------------
  // What the browser would open

  /** After the page's own listeners, which may refuse the browser's window
   * because the page draws one of its own: those of the element, and those
   * around it, where many pages have one for all (React does). A listener that
   * keeps the event to itself is the last one. */
  const afterThePage = (event, then) => {
    const done = new AbortController()
    const { signal } = done
    const last = (same) => {
      const ends = same.currentTarget === globalThis || same.cancelBubble
      if (same !== event || !ends) return
      done.abort()
      if (same.defaultPrevented) return
      same.preventDefault()
      then()
    }
    for (const at of event.composedPath()) {
      at.addEventListener(event.type, last, { signal, passive: false })
    }
    setTimeout(() => done.abort())
  }
  const begin = (el, kind) => {
    el.focus({ preventScroll: true })
    open(el, kind)
    look()
  }
  const ask = (event, el, kind) => {
    afterThePage(event, () => begin(el, kind))
  }
  const targetOf = (event) => {
    const [el] = event.composedPath()
    return el instanceof Element ? (el.closest('select') ?? el) : null
  }

  const onPress = (event) => {
    const el = event.isTrusted && !event.button && targetOf(event)
    if (el && kindOf(el) === 'list') ask(event, el, 'list')
  }
  /** A list of several choices stands open in the page, and the browser takes a
   * finger's tap in it without a press: its touches are all there is. */
  const onTouch = (event) => {
    const el = event.isTrusted && targetOf(event)
    if (!el || !el.multiple || kindOf(el) !== 'list') return
    const [{ clientX, clientY }] = event.changedTouches
    const lift = (end) => {
      const [to] = end.changedTouches
      const far = Math.hypot(to.clientX - clientX, to.clientY - clientY)
      const isTap = far < SLOP && end.timeStamp - event.timeStamp < TAP_MS
      if (isTap && end.cancelable) ask(end, el, 'list')
    }
    el.addEventListener('touchend', lift, { once: true, capture: true })
  }
  const onClick = (event) => {
    const el = targetOf(event)
    const kind = el && kindOf(el)
    // A page's own button may click a colour's field for the person.
    const theirs = kind === 'color' ? navigator.userActivation.isActive : event.isTrusted
    if (theirs && (kind === 'date' || kind === 'color')) ask(event, el, kind)
  }
  /** The keys that open it: on a Mac the arrows alone do. */
  let arrows = false
  const onKey = (event) => {
    const { key, altKey, ctrlKey, metaKey } = event
    const isArrow = key === 'ArrowDown' || key === 'ArrowUp'
    const el = event.isTrusted && !ctrlKey && !metaKey && targetOf(event)
    const kind = el && kindOf(el)
    if (kind !== 'list' && kind !== 'date') return
    const inList = kind === 'list' && (key === ' ' || (isArrow && arrows))
    if (inList || key === 'F4' || (isArrow && altKey)) ask(event, el, kind)
  }
  const listeners = [
    ['mousedown', onPress],
    ['touchstart', onTouch],
    ['click', onClick],
    ['keydown', onKey],
  ]

  // -------------------------------------------------------------------------
  // Answering

  const changedBy = (el) => {
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }))
    el.dispatchEvent(new Event('change', { bubbles: true }))
  }

  const pick = (el, picked) => {
    const { offered } = asked
    const names = namesOf(el)
    const byName = new Map([...names].map(([option, name]) => [name, option]))
    /** The option of a number, or the one the page put in its place since. */
    const optionOf = (number) => {
      const one = offered.get(number)
      const option = one?.option.deref()
      return option?.closest('select') === el ? option : byName.get(one?.name)
    }
    const wanted = new Set(picked.map(optionOf).filter(Boolean))
    if (wanted.size < picked.length) return 'gone'
    if (!el.multiple) {
      const [option] = wanted
      if (!option || option.selected || option.matches(':disabled')) return 'done'
      option.selected = true
      changedBy(el)
      return 'done'
    }
    // What was not offered (hidden, or too far down a long list) stays as it is.
    const known = new Set([...offered.values()].map(({ name }) => name))
    const wasOffered = (option) => {
      const number = numbersOf(el).of.get(option)
      return number === undefined ? known.has(names.get(option)) : offered.has(number)
    }
    let other = false
    for (const option of names.keys()) {
      const same = option.selected === wanted.has(option)
      if (same || option.matches(':disabled') || !wasOffered(option)) continue
      option.selected = wanted.has(option)
      other = true
    }
    if (other) changedBy(el)
    return 'done'
  }

  const write = (el, value) => {
    const before = el.value
    if (value === before) return 'done'
    el.value = value
    // What is no date of this kind becomes nothing.
    if (value && !el.value) {
      el.value = before
      return 'bad'
    }
    if (el.value !== before) changedBy(el)
    return 'done'
  }

  /** `done`, `gone` (nothing waits for this answer), or `bad` (no value for
   * it, and it is asked on). */
  const answer = ({ n, ok, picked, value }) => {
    if (asked?.n !== n) return 'gone'
    const { el, kind } = asked
    if (kind !== 'file' && kindOf(el) !== kind) {
      close()
      return 'gone'
    }
    let done = 'done'
    if (ok && kind === 'list') done = pick(el, picked)
    else if (ok && kind !== 'file') done = write(el, value)
    else if (!ok && kind === 'file') el.dispatchEvent(new Event('cancel', { bubbles: true }))
    if (done !== 'bad') close()
    return done
  }

  // -------------------------------------------------------------------------

  globalThis.iiiAsk = {
    start() {
      if (on) return
      on = true
      said = 'null'
      for (const [type, listener] of listeners) {
        addEventListener(type, listener, { capture: true, passive: type === 'touchstart' })
      }
      globalThis.iiiField.choosing({
        is: (el) => kindOf(el) !== null,
        open: (el) => begin(el, kindOf(el)),
      })
    },
    stop() {
      on = false
      globalThis.iiiField.choosing(null)
      for (const [type, listener] of listeners) {
        removeEventListener(type, listener, { capture: true })
      }
      close()
    },
    keys(ofMac) {
      arrows = ofMac
    },
    /** The page wants files for `el`: Chromium says so, and not an event. */
    file(el) {
      open(el, 'file')
      changed = false
      asked.place = String(rectOf(el).map(Math.round))
      const state = describe()
      said = JSON.stringify(state)
      timer = setTimeout(look, LOOK_MS)
      // For the operator's rules: whose the document is, and what is around it.
      const { href, ancestorOrigins } = location
      return { ...state, origins: [self.origin, href.slice(0, 2_000), ...ancestorOrigins] }
    },
    answer,
  }
  globalThis.iiiAsk.start()
})()
