// Looks at a drawn page as a person would: what goes past its frame, words cut or too small, colours too close, things
// too small to press; and what is under a point. It runs right before the picture, in a world of its own: the page can't
// change the functions it calls. What it can't be sure of it says apart (`unsure`), and never as a fault.
//
// ask: { w, h, press, grow, points: [[x, y]] } in points of the screen. Only what is inside the frame is judged.
(ask) => {
  const { w: W, h: H, press } = ask
  const MOST = 20000
  const EACH = 14

  // An element's name can hide a property (<form><input name="id">), so those are read from the prototypes.
  const reads = (proto, name) => {
    const { get } = Object.getOwnPropertyDescriptor(proto, name)
    return (it) => get.call(it)
  }
  const calls = (proto, name) => {
    const does = proto[name]
    return (it, ...args) => does.apply(it, args)
  }
  const idOf = reads(Element.prototype, 'id')
  const tagOf = reads(Element.prototype, 'localName')
  const classOf = reads(Element.prototype, 'classList')
  const htmlOf = reads(Element.prototype, 'outerHTML')
  const childrenOf = reads(Element.prototype, 'children')
  const parentOf = reads(Node.prototype, 'parentElement')
  const nodesOf = reads(Node.prototype, 'childNodes')
  const textOf = reads(Node.prototype, 'textContent')
  const boxOf = calls(Element.prototype, 'getBoundingClientRect')
  const attr = calls(Element.prototype, 'getAttribute')
  const matches = calls(Element.prototype, 'matches')
  const closest = calls(Element.prototype, 'closest')
  const checkVisibility = calls(Element.prototype, 'checkVisibility')
  const holds = calls(Node.prototype, 'contains')
  const all = (selector) => [...Document.prototype.querySelectorAll.call(document, selector)]
  const stackAt = (x, y) => Document.prototype.elementsFromPoint.call(document, x, y)
  const topAt = (x, y) => Document.prototype.elementFromPoint.call(document, x, y)
  const root = reads(Document.prototype, 'documentElement')(document)
  const body = reads(Document.prototype, 'body')(document) ?? root

  const round = (n) => Math.round(n * 10) / 10
  const place = (box) => ({
    x: round(box.left),
    y: round(box.top),
    w: round(box.right - box.left),
    h: round(box.bottom - box.top),
  })
  const meet = (a, b) => ({
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom),
  })
  const empty = (box) => box.right - box.left < 0.5 || box.bottom - box.top < 0.5
  const union = (boxes) => ({
    left: Math.min(...boxes.map((b) => b.left)),
    top: Math.min(...boxes.map((b) => b.top)),
    right: Math.max(...boxes.map((b) => b.right)),
    bottom: Math.max(...boxes.map((b) => b.bottom)),
  })
  const FRAME = { left: 0, top: 0, right: W, bottom: H }
  const says = /[\p{L}\p{N}]/u
  const quoted = (text) => {
    const words = text
      .replace(/[\s\p{Cc}\p{Cf}]+/gu, ' ')
      .replace(/["\u201c-\u201f\u00ab\u00bb\u2033\u300c-\u300f\uff02]/g, "'")
      .trim()
    return `"${words.length > 40 ? `${words.slice(0, 39)}…` : words}"`
  }

  // ---- a selector that finds one element ----

  const plain = /^[A-Za-z][\w-]*$/
  const alone = (selector) => {
    try {
      return all(selector).length === 1
    } catch {
      return false
    }
  }
  const selectorOf = (element) => {
    let path = ''
    let it = element
    for (let depth = 0; it && it !== body && it !== root && depth < 9; depth++) {
      const id = idOf(it)
      const join = (step) => (path ? `${step} > ${path}` : step)
      if (plain.test(id) && alone(`#${id}`)) return join(`#${id}`)
      const tag = tagOf(it)
      const classes = [...classOf(it)].filter((name) => plain.test(name)).slice(0, 2)
      let step = [tag, ...classes].join('.')
      if (alone(join(step))) return join(step)
      const parent = parentOf(it)
      const same = parent ? [...childrenOf(parent)].filter((other) => tagOf(other) === tag) : []
      if (same.length > 1) step += `:nth-of-type(${same.indexOf(it) + 1})`
      path = join(step)
      if (alone(path)) return path
      it = parent
    }
    return path || tagOf(element)
  }

  // ---- what shows of each element ----

  const elements = [body, ...all('body *')].slice(0, MOST)
  const known = new Map()
  const styleOf = (it) => known.get(it)?.style ?? getComputedStyle(it)
  /** The box inside the borders: what `overflow` cuts at. */
  const inner = (it, style, box) => {
    const scale = it.offsetWidth ? (box.right - box.left) / it.offsetWidth : 1
    const side = (name) => (Number.parseFloat(style[name]) || 0) * scale
    return {
      left: box.left + side('borderLeftWidth'),
      top: box.top + side('borderTopWidth'),
      right: box.right - side('borderRightWidth'),
      bottom: box.bottom - side('borderBottomWidth'),
    }
  }
  const keeps = (style) =>
    style.transform !== 'none' ||
    style.filter !== 'none' ||
    style.perspective !== 'none' ||
    /paint|layout|strict|content/.test(style.contain)

  for (const it of elements) {
    const style = getComputedStyle(it)
    const above = known.get(parentOf(it))
    const box = boxOf(it)
    // What cuts this element: its parent's cuts, unless it is placed by somebody further up.
    let cuts = above?.within ?? null
    if (style.position === 'absolute') cuts = above?.placedIn ?? null
    if (style.position === 'fixed') cuts = above?.fixedIn ?? null
    let within = cuts
    const cut = (name) => style[name] === 'hidden' || style[name] === 'clip'
    const scroll = (name) => style[name] === 'auto' || style[name] === 'scroll'
    // On <html> and <body> it is the frame that cuts.
    const flat = style.display === 'inline' || style.display === 'contents'
    if (it !== body && !flat && (style.overflowX !== 'visible' || style.overflowY !== 'visible')) {
      within = {
        it,
        style,
        box: inner(it, style, box),
        cutX: cut('overflowX'),
        cutY: cut('overflowY'),
        scrollX: scroll('overflowX'),
        scrollY: scroll('overflowY'),
        up: cuts,
      }
    }
    const placed = style.position !== 'static' || keeps(style)
    known.set(it, {
      style,
      box,
      within,
      placedIn: placed ? within : (above?.placedIn ?? null),
      fixedIn: keeps(style) ? within : (above?.fixedIn ?? null),
      opacity: (above?.opacity ?? 1) * Number(style.opacity),
      shows: checkVisibility(it, { visibilityProperty: true, opacityProperty: true, contentVisibilityAuto: true }),
    })
  }
  const shownPart = (it, box) => {
    let part = meet(box, FRAME)
    for (let link = known.get(it)?.within; link; link = link.up) part = meet(part, link.box)
    return part
  }

  // ---- what is found ----

  const found = []
  const groups = new Map()
  const unsure = new Map()
  /** Things alike are told once, with how many there are. */
  const tell = (what, key, it, box, say, word) => {
    const group = groups.get(`${what} ${key}`)
    if (group) {
      group.more++
      return
    }
    const one = { what, more: 0, selector: selectorOf(it), place: place(box), say, word }
    groups.set(`${what} ${key}`, one)
    found.push(one)
  }
  const kindOf = (it) => [tagOf(it), ...[...classOf(it)].slice(0, 3)].join('.')
  const doubt = (key, words) => {
    if (!unsure.has(key) && unsure.size < 10) unsure.set(key, words)
  }

  // ---- words ----

  const SILENT = 'script, style, noscript, template, title, option, textarea'
  const lines = (node) => {
    const range = document.createRange()
    range.selectNodeContents(node)
    return [...range.getClientRects()].filter((box) => !empty(box))
  }
  const blockOf = (it) => {
    let at = it
    while (parentOf(at) && /^(inline|contents)$/.test(styleOf(at).display)) at = parentOf(at)
    return at
  }
  /** The lines of a piece of text that show, and whether something cut them. */
  const cutBy = (it, boxes) => {
    let left = boxes
    let short = false
    for (let link = known.get(it)?.within; link && left.length; link = link.up) {
      const { box, style } = link
      const part = (line) => {
        const seen = meet(line, box)
        return {
          line,
          x: Math.max(0, seen.right - seen.left) / (line.right - line.left),
          y: Math.max(0, seen.bottom - seen.top) / (line.bottom - line.top),
          lost: Math.max(box.left - line.left, line.right - box.right),
        }
      }
      let parts = left.map(part)
      if (link.scrollX) parts = parts.filter((p) => p.x > 0.8)
      if (link.scrollY) parts = parts.filter((p) => p.y > 0.8)
      const gone = (p) => (link.cutX && p.x < 0.05) || (link.cutY && p.y < 0.05)
      // Nothing of it is there: a closed panel, the next slide, words for a screen reader.
      if (parts.every(gone) || (box.right - box.left) * (box.bottom - box.top) < 5) return { left: [], short }
      // An ellipsis is only for the words right inside: not for those of a box in it, nor of a row of boxes.
      const dots = style.textOverflow !== 'clip' && !/flex|grid/.test(style.display) && blockOf(it) === link.it
      const clamp = style.webkitLineClamp !== 'none'
      const fades = style.maskImage && style.maskImage !== 'none'
      const wide = link.cutX && parts.some((p) => p.lost > 2)
      const tall = link.cutY && parts.some((p) => p.y < 0.75)
      if ((wide && !dots && !clamp && !fades) || (tall && !clamp && !fades)) {
        return { left: parts.filter((p) => !gone(p)).map((p) => p.line), short, by: link, wide, tall }
      }
      short ||= wide || tall
      left = parts.filter((p) => !gone(p)).map((p) => meet(p.line, box))
    }
    return { left, short }
  }

  /** The nearest box with an edge a person sees, of the flow these words are in. */
  const heldBy = (it) => {
    for (let at = it; at && at !== body; at = parentOf(at)) {
      const { style, box } = known.get(at) ?? {}
      if (!style) return null
      const bordered = ['Top', 'Right', 'Bottom', 'Left'].every((s) => Number.parseFloat(style[`border${s}Width`]) > 0)
      const filled = !/^rgba\(.*, 0\)$|^transparent$/.test(style.backgroundColor) || style.backgroundImage !== 'none'
      if ((bordered || filled) && style.display !== 'inline' && style.display !== 'contents') return { it: at, box }
      if (style.position === 'absolute' || style.position === 'fixed' || style.transform !== 'none') return null
      if (['Top', 'Right', 'Bottom', 'Left'].some((s) => Number.parseFloat(style[`margin${s}`]) < 0)) return null
    }
    return null
  }

  const texts = []
  let lowest = null
  let anything = false
  const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT)
  for (let count = 0; walker.nextNode() && count < MOST; count++) {
    const node = walker.currentNode
    const it = parentOf(node)
    const words = node.data
    if (!it || !words.trim()) continue
    const its = known.get(it)
    if (!its?.shows || closest(it, SILENT)) continue
    const boxes = lines(node)
    if (!boxes.length) continue
    const { left, short, by, wide } = cutBy(it, boxes)
    if (!left.length) continue
    anything = true
    const real = says.test(words)
    const whole = union(left)
    if (by && real) {
      const how = wide ? 'at its side' : 'at the bottom'
      tell('cut_text', kindOf(it) + kindOf(by.it), it, whole, () => `${quoted(words)} is cut ${how} by its box`, 'like it')
    }
    if (whole.top > H - 0.5 || whole.bottom > H + 1) {
      if (!lowest || whole.bottom > lowest.box.bottom) lowest = { it, box: whole, words }
    }
    if (whole.right <= 0 || whole.left >= W || whole.top >= H || whole.bottom <= 0) continue
    if (real && !by && (whole.right > W + 1 || whole.left < -1)) {
      const past = Math.round(Math.max(whole.right - W, -whole.left))
      const edge = whole.right > W + 1 ? 'right' : 'left'
      tell('overflow', `edge${kindOf(it)}`, it, whole, () => `${quoted(words)} goes ${past} points past the ${edge} edge`, 'like it')
    } else if (real && !by && !short) {
      const box = heldBy(it)
      if (box && known.get(box.it).within?.it !== box.it) {
        const past = Math.max(whole.right - box.box.right, box.box.left - whole.left, whole.bottom - box.box.bottom - 2)
        if (past > 3) {
          const say = () => `${quoted(words)} goes ${Math.round(past)} points out of its own box`
          tell('overflow', `box${kindOf(box.it)}`, it, whole, say, 'like it')
        }
      }
    }
    if (real) texts.push({ it, words, boxes: left, whole })
  }

  // A bar that stays where it is hides what is under it until somebody scrolls, and a picture doesn't scroll. One that
  // takes more than a third of the screen is a sheet, and hides the page on purpose.
  const barOver = (it) => {
    for (let at = it; at && at !== body && at !== root; at = parentOf(at)) {
      if (styleOf(at).position !== 'fixed') continue
      const box = boxOf(at)
      return box.bottom - box.top < H / 3 && box.right - box.left > W / 2 ? at : null
    }
    return null
  }
  const hidden = texts.filter(({ it, whole }) => {
    const [x, y] = [(whole.left + whole.right) / 2, (whole.top + whole.bottom) / 2]
    const bar = x > 0 && x < W && y > 0 && y < H ? barOver(topAt(x, y)) : null
    return bar && !holds(bar, it)
  })
  if (hidden.length) {
    const more = hidden.length > 1 ? ` and ${hidden.length - 1} more` : ''
    doubt('hidden', `${quoted(hidden[0].words)}${more}, under a bar that stays: make the screen taller to show it`)
  }

  // Letters: what the page asks for, times how much it is made larger or smaller.
  const sizeOf = (it, style) => {
    const size = Number.parseFloat(style.fontSize)
    if (it instanceof SVGElement) {
      const matrix = it.getScreenCTM?.()
      return matrix ? size * Math.hypot(matrix.a, matrix.b) : size
    }
    let at = it
    while (at && !at.offsetWidth) at = parentOf(at)
    const box = at && boxOf(at)
    const scale = box ? (box.right - box.left) / at.offsetWidth : 1
    // Turned, a box is wider than it is: then it says nothing of the scale.
    const turned = at && /matrix/.test(styleOf(at).transform)
    return turned || Math.abs(scale - 1) < 0.02 ? size : size * scale
  }
  for (const { it, words, whole } of texts) {
    const size = sizeOf(it, styleOf(it))
    if (size < 10.95 && !closest(it, 'sup, sub')) {
      const points = round(size)
      tell('small_text', `${points}${kindOf(it)}`, it, whole, () => `${quoted(words)} is ${points} points: 11 is the least`, 'of its kind')
    }
  }

  // ---- pictures and fields past the edge, and the bottom ----

  for (const it of elements) {
    const { box, shows } = known.get(it)
    if (!shows || !matches(it, 'img, video, canvas, svg, button, input, select, textarea, iframe')) continue
    if (parentOf(it) && closest(parentOf(it), 'svg')) continue
    const part = shownPart(it, box)
    if (!empty(part)) anything = true
    if (known.get(it).within || closest(it, '[aria-hidden="true"]')) continue
    if (box.left >= 0 && box.left < W - 1 && box.right > W + 8 && box.top < H && !empty(box)) {
      const past = Math.round(box.right - W)
      tell('overflow', `edge${kindOf(it)}`, it, box, () => `this ${tagOf(it)} goes ${past} points past the right edge`, 'like it')
    }
    if (box.bottom > H + 1 && box.top > 0 && !empty(box) && (!lowest || box.bottom > lowest.box.bottom)) {
      if (!matches(it, 'svg, canvas') && styleOf(it).position !== 'absolute') lowest = { it, box, words: '' }
    }
    if (matches(it, 'input') && it.value && it.scrollWidth > it.clientWidth + 2 && styleOf(it).textOverflow === 'clip') {
      tell('cut_text', kindOf(it), it, box, () => `${quoted(String(it.value))} doesn't fit in its field`, 'like it')
    }
  }
  if (lowest) {
    const tall = Math.ceil(lowest.box.bottom)
    const what = lowest.words ? ` (${quoted(lowest.words)})` : ''
    const say = () =>
      `the page goes on to ${tall} points${what} and the screen ends at ${H}: make the screen taller, or let a part of it scroll`
    tell('overflow', 'bottom', lowest.it, lowest.box, say, '')
  }

  // ---- things to press ----

  const PRESSED =
    'a[href], button, input:not([type="hidden"]), select, textarea, summary, [onclick], [role="button"], [role="link"], ' +
    '[role="tab"], [role="switch"], [role="checkbox"], [role="radio"], [role="menuitem"], [role="option"]'
  let pressed = 0
  for (const it of all(PRESSED)) {
    if (pressed >= 400) break
    const its = known.get(it)
    if (!its || matches(it, ':disabled, [aria-disabled="true"], [inert], [inert] *')) continue
    const outer = parentOf(it) && closest(parentOf(it), PRESSED)
    if (outer) continue
    const tick = matches(it, 'input[type="checkbox"], input[type="radio"], input[type="file"]')
    const labels = it.labels ? [...it.labels] : []
    const main = tick && labels.length ? labels[0] : it
    const { shows, style } = known.get(main) ?? its
    if (!shows) continue
    // A link in a sentence is as tall as its line.
    if (style.display === 'inline' && !tick) {
      const parent = parentOf(it)
      const beside = parent && [...nodesOf(parent)].some((node) => node.nodeType === 3 && says.test(node.data))
      if (beside) continue
    }
    const box = boxOf(main)
    const part = shownPart(main, box)
    if (empty(part)) continue
    if (part.right - part.left >= press - 0.5 && part.bottom - part.top >= press - 0.5) continue
    // Less of it shows than there is: it comes into view when its list is scrolled.
    if (part.right - part.left < (box.right - box.left) * 0.6 || part.bottom - part.top < (box.bottom - box.top) * 0.6) continue
    pressed++
    const x = (part.left + part.right) / 2
    const y = (part.top + part.bottom) / 2
    const here = (atX, atY) => {
      if (atX < 0 || atY < 0 || atX >= W || atY >= H) {
        return atX >= box.left && atX < box.right && atY >= box.top && atY < box.bottom
      }
      const top = topAt(atX, atY)
      return !!top && (holds(it, top) || labels.some((label) => holds(label, top)))
    }
    if (!here(x, y)) continue
    // An area to press can be larger than what is drawn (::after with a margin), so it is felt out.
    const far = (dx, dy) => {
      let step = 0
      while (step < press && here(x + dx * (step + 1), y + dy * (step + 1))) step++
      return step
    }
    const wide = Math.max(far(-1, 0) + far(1, 0) + 1, Math.round(part.right - part.left))
    const tall = Math.max(far(0, -1) + far(0, 1) + 1, Math.round(part.bottom - part.top))
    if (wide >= press - 1 && tall >= press - 1) continue
    const label = attr(it, 'aria-label') || textOf(main).trim() || attr(it, 'placeholder') || attr(it, 'title') || ''
    const name = says.test(label) ? quoted(label) : `this ${tagOf(it)}`
    const say = () => `${name} is ${wide} by ${tall} points to press: ${press} by ${press} is the least here`
    tell('small_target', `${kindOf(main)}${Math.round(tall / 4)}`, it, box, say, 'like it')
  }

  // ---- colours ----

  const pixel = new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true })
  const colours = new Map()
  /** Any colour CSS can say, as [red, green, blue, how opaque]. */
  const colour = (text) => {
    let rgba = colours.get(text)
    if (!rgba) {
      pixel.clearRect(0, 0, 1, 1)
      pixel.fillStyle = '#000'
      pixel.fillStyle = text
      pixel.fillRect(0, 0, 1, 1)
      const [r, g, b, a] = pixel.getImageData(0, 0, 1, 1).data
      rgba = [r, g, b, a / 255]
      colours.set(text, rgba)
    }
    return rgba
  }
  const over = (top, under) => {
    const [r, g, b, a] = top
    const mix = (up, down) => up * a + down * (1 - a)
    return [mix(r, under[0]), mix(g, under[1]), mix(b, under[2]), 1]
  }
  const light = ([r, g, b]) => {
    const line = (c) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4)
    return 0.2126 * line(r) + 0.7152 * line(g) + 0.0722 * line(b)
  }
  const ratio = (a, b) => {
    const [x, y] = [light(a), light(b)]
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
  }
  const hex = (rgb) => `#${rgb.slice(0, 3).map((c) => Math.round(c).toString(16).padStart(2, '0')).join('')}`
  const COLOUR = /(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\([^()]*\)|#[0-9a-f]{3,8}\b/gi
  /** The colours an element may paint at a point, `null` when nobody can say. An empty list: none. */
  const paint = (it) => {
    const style = styleOf(it)
    if (it instanceof SVGGeometryElement) {
      if (/^url/.test(style.fill)) return null
      if (style.fill === 'none') return []
      const [r, g, b, a] = colour(style.fill)
      return [[[r, g, b, a * Number(style.fillOpacity) * Number(style.opacity)]]]
    }
    if (matches(it, 'img, video, canvas, iframe, object, embed, image, use, picture')) return null
    const layers = []
    if (style.backgroundImage !== 'none' && style.backgroundClip !== 'text') {
      if (/url\(|image\(|image-set\(|element\(/.test(style.backgroundImage)) return null
      const stops = style.backgroundImage.match(COLOUR)
      if (!stops) return null
      layers.push(stops.map(colour))
    }
    const fill = colour(style.backgroundColor)
    if (fill[3] > 0) layers.push([fill])
    for (const pseudo of ['::before', '::after']) {
      const own = getComputedStyle(it, pseudo)
      if (own.content === 'none' || own.content === 'normal' || own.position === 'static') continue
      const paints = own.backgroundImage !== 'none' || colour(own.backgroundColor)[3] > 0.02
      const area = (Number.parseFloat(own.width) || 0) * (Number.parseFloat(own.height) || 0)
      const box = known.get(it)?.box ?? boxOf(it)
      if (paints && area > (box.right - box.left) * (box.bottom - box.top) * 0.4) return null
    }
    return layers
  }
  const changes = (style) =>
    style.mixBlendMode !== 'normal' || (style.filter !== 'none' && !/^(blur|drop-shadow)\(/.test(style.filter))

  // So that a point finds what lets a press through, too.
  const touch = new CSSStyleSheet()
  touch.replaceSync('*, *::before, *::after { pointer-events: auto !important }')
  const sheets = document.adoptedStyleSheets
  document.adoptedStyleSheets = [...sheets, touch]
  try {
    const dark = /dark/.test(getComputedStyle(root).colorScheme) && !/light/.test(getComputedStyle(root).colorScheme)
    const base = dark ? [18, 18, 18, 1] : [255, 255, 255, 1]
    for (const { it, words, boxes, whole } of texts) {
      const line = boxes.map((box) => meet(box, FRAME)).find((box) => !empty(box))
      if (!line || closest(it, ':disabled, [aria-disabled="true"]')) continue
      const stack = stackAt((line.left + line.right) / 2, (line.top + line.bottom) / 2)
      const at = stack.findIndex((other) => other === it || holds(it, other))
      if (at < 0) continue
      const style = styleOf(it)
      // Under a dialog or behind a veil nobody is asked to read it.
      const veil = stack.slice(0, at).some((other) => {
        if ((known.get(other)?.opacity ?? 1) < 0.02) return false
        const layers = paint(other)
        return !layers || layers.some((layer) => layer.some((c) => c[3] > 0.02))
      })
      if (veil) continue
      const size = sizeOf(it, style)
      const bold = Number(style.fontWeight) >= 700
      const need = size >= 24 || (bold && size >= 18.66) ? 3 : 4.5
      const ink = colour(it instanceof SVGElement ? style.fill : style.webkitTextFillColor)
      const cant = (why) => doubt(kindOf(it) + why, `the contrast of ${quoted(words)}, ${why}`)
      let tinted = false
      for (let up = it; up && up !== root; up = parentOf(up)) tinted ||= changes(styleOf(up))
      if (tinted || (style.backgroundClip === 'text' && ink[3] < 0.5)) {
        cant('whose colours are blended')
        continue
      }
      const layers = []
      let ground = null
      let blind = false
      for (const under of stack.slice(at)) {
        if ((known.get(under)?.opacity ?? 1) < 0.02) continue
        const own = paint(under)
        if (!own) {
          blind = true
          break
        }
        layers.push(...own)
        if (own.some((layer) => layer.every((c) => c[3] > 0.99))) {
          ground = under
          break
        }
      }
      if (blind) {
        cant('over a picture')
        continue
      }
      let behind = [base]
      for (const layer of layers.reverse()) {
        const next = []
        for (const under of behind) for (const top of layer) next.push(over(top, under))
        behind = next.slice(0, 64)
      }
      // How much of it shows through: its own part, up to what holds its background.
      let opacity = 1
      for (let up = it; up && up !== root && !(ground && holds(up, ground)); up = parentOf(up)) {
        opacity *= Number(styleOf(up).opacity)
      }
      const seen = behind.map((under) => ({ under, rate: ratio(over([ink[0], ink[1], ink[2], ink[3] * opacity], under), under) }))
      const best = Math.max(...seen.map((s) => s.rate))
      if (best >= need) {
        if (seen.some((s) => s.rate < need)) cant('over a gradient')
        continue
      }
      if (style.textShadow !== 'none') {
        cant('which has a shadow')
        continue
      }
      const one = seen[0]
      const shown = hex(over([ink[0], ink[1], ink[2], ink[3] * opacity], one.under))
      const say = () =>
        `${quoted(words)} is ${Math.floor(best * 10) / 10} to 1 against what is behind it (${shown} on ${hex(one.under)}): ${need} to 1 is the least`
      tell('low_contrast', `${shown}${hex(one.under)}${need}`, it, whole, say, 'in these colours')
    }

    // ---- what is under a point ----

    const under = ask.points.map(([x, y]) => {
      const [atX, atY] = [Math.min(Math.max(x, 0), W - 1), Math.min(Math.max(y, 0), H - 1)]
      const stack = stackAt(atX, atY).filter((it) => (known.get(it)?.opacity ?? 1) >= 0.02)
      let it = stack.find((other) => other !== root && other !== body)
      if (!it) return null
      if (it instanceof SVGElement) it = it.ownerSVGElement && !matches(it, 'text, tspan') ? it.ownerSVGElement : it
      const text = (it.innerText ?? textOf(it) ?? '').replace(/\s+/g, ' ').trim()
      return {
        selector: selectorOf(it),
        text: text.slice(0, 200),
        html: htmlOf(it).replace(/data:[^"')\s]{40,}/g, 'data:…').slice(0, 600),
        place: place(boxOf(it)),
      }
    })

    if (!anything) {
      found.unshift({ what: 'trouble', more: 0, say: () => 'the page shows nothing: no words and no picture', word: '' })
    }
    const counts = {}
    const told = found.filter((one) => (counts[one.what] = (counts[one.what] ?? 0) + 1) <= EACH)
    return {
      more: found.length - told.length,
      found: told.map(({ what, more, selector, place: at, say, word }) => ({
        what,
        detail: say() + (more ? ` (${more} more ${word})` : ''),
        selector,
        place: at,
      })),
      unsure: [...unsure.values()],
      under,
    }
  } finally {
    document.adoptedStyleSheets = sheets
    // The picture of a screen no window is as large as is cut out of the page, and ends where the page does: a page
    // shorter than its screen still fills it.
    if (ask.grow) {
      root.style.setProperty('min-width', `${W}px`, 'important')
      root.style.setProperty('min-height', `${H}px`, 'important')
    }
  }
}
