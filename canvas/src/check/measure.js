// Looks at a drawn page as a person would: what goes past its frame, words cut or too small, colours too close, things
// too small to press; and what is under a point. It runs right before the picture, in a world of its own: the page can't
// change the functions it calls. What it can't be sure of it says apart (`unsure`), and so what is wrong only if nobody
// meant it (`remarks`): neither is a fault.
//
// It is written for Chromium 114 and later, and tried with 114, 121, 130, 149 and 151. 101 and 107 do every check too,
// and draw some colours of now as if they weren't there. Each check has a `check` around it: one that a browser has no
// way to do is in `missed`, and the others are done.
//
// ask: { w, h, press, grow, points: [[x, y]] } in points of the screen. Only what is inside the frame is judged.
(ask, tools) => {
  const { w: W, h: H, press } = ask
  const {
    all,
    attr,
    body,
    boxOf,
    bringing,
    classOf,
    closest,
    colour,
    empty,
    find,
    findAll,
    hex,
    holds,
    htmlOf,
    matches,
    meet,
    nodesOf,
    onScreen,
    over,
    parentOf,
    place,
    quoted,
    ratio,
    root,
    round,
    says,
    selectorOf,
    showing,
    stackAt,
    tagOf,
    textOf,
    topAt,
    union,
  } = tools
  const MOST = 20000
  const EACH = 14

  const FRAME = { left: 0, top: 0, right: W, bottom: H }
  const missed = new Map()
  /** What this browser has no way to check costs that check and no other, and is told. */
  const check = (what, work, otherwise) => {
    try {
      return work()
    } catch (error) {
      if (!missed.has(what)) missed.set(what, String(error?.message ?? error).slice(0, 120))
      return otherwise
    }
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

  /** Turned, a box is larger than what is in it, and says nothing of where that is. */
  const turns = (style) => {
    const flat = /^matrix\(([^)]+)\)/.exec(style.transform)
    if (flat) return Math.abs(Number(flat[1].split(',')[1])) > 0.02
    return style.transform !== 'none' || (style.rotate ?? 'none') !== 'none'
  }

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
    const opacity = (above?.opacity ?? 1) * Number(style.opacity)
    const gone = (above?.gone ?? false) || style.display === 'none'
    const seen = () => !gone && opacity > 0 && style.display !== 'contents' && style.visibility === 'visible'
    known.set(it, {
      style,
      box,
      within,
      placedIn: placed ? within : (above?.placedIn ?? null),
      fixedIn: keeps(style) ? within : (above?.fixedIn ?? null),
      opacity,
      gone,
      turned: (above?.turned ?? false) || turns(style),
      shows: showing(it) ?? seen(),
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
  const remarks = []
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

  /** Whether a person sees where the box is, and not only what is in it. */
  const drawn = (style) => {
    const filled = !/^rgba\(.*, 0\)$|^transparent$/.test(style.backgroundColor) || style.backgroundImage !== 'none'
    return filled || ['Top', 'Bottom'].some((side) => Number.parseFloat(style[`border${side}Width`]) > 0)
  }
  const PRESSED =
    'a[href], button, input:not([type="hidden"]), select, textarea, summary, [onclick], [role="button"], [role="link"], ' +
    '[role="tab"], [role="switch"], [role="checkbox"], [role="radio"], [role="menuitem"], [role="option"]'
  const nameOf = (it, main) => {
    const label = attr(it, 'aria-label') || textOf(main).trim() || attr(it, 'placeholder') || attr(it, 'title') || ''
    return says.test(label) ? quoted(label) : `this ${tagOf(it)}`
  }

  // ---- words ----

  const SILENT = 'script, style, noscript, template, title, option, textarea'
  const lines = (node) => {
    const range = document.createRange()
    range.selectNodeContents(node)
    return [...range.getClientRects()].map((box) => onScreen(parentOf(node), box)).filter((box) => !empty(box))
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
      // Until Chromium 119 it has only the name with a prefix.
      const fades = (style.maskImage ?? style.webkitMaskImage ?? 'none') !== 'none'
      const wide = link.cutX && parts.some((p) => p.lost > 2)
      const tall = link.cutY && parts.some((p) => p.y < 0.75)
      if ((wide && !dots && !clamp && !fades) || (tall && !clamp && !fades)) {
        // The box ends where the screen does: what it cuts goes on below.
        const below = tall && !wide && box.bottom > H - 2
        return { left: parts.filter((p) => !gone(p)).map((p) => p.line), short, by: link, wide, tall, below }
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
  let half = null
  let anything = false
  const readWords = (node) => {
    const it = parentOf(node)
    const words = node.data
    if (!it || !words.trim()) return
    const its = known.get(it)
    if (!its?.shows || closest(it, SILENT)) return
    const boxes = lines(node)
    if (!boxes.length) return
    const { left, short, by, wide, below } = check('words cut by their box', () => cutBy(it, boxes), { left: boxes })
    if (!left.length) return
    anything = true
    const real = says.test(words)
    const whole = union(left)
    if (below) {
      half ??= { words, it: by.it }
    } else if (by && real) {
      const how = wide ? 'at its side' : 'at the bottom'
      tell('cut_text', kindOf(it) + kindOf(by.it), it, whole, () => `${quoted(words)} is cut ${how} by its box`, 'like it')
    }
    if (!below && (whole.top > H - 0.5 || whole.bottom > H + 1)) {
      if (!lowest || whole.bottom > lowest.box.bottom) lowest = { it, box: whole, words }
    }
    if (whole.right <= 0 || whole.left >= W || whole.top >= H || whole.bottom <= 0) return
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
  const WORDS = 'the words of the page'
  check(WORDS, () => {
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT)
    for (let count = 0; walker.nextNode() && count < MOST; count++) readWords(walker.currentNode)
  })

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
  check('words under a bar that stays', () => {
    const hidden = texts.filter(({ it, whole }) => {
      const [x, y] = [(whole.left + whole.right) / 2, (whole.top + whole.bottom) / 2]
      const bar = x > 0 && x < W && y > 0 && y < H ? barOver(topAt(x, y)) : null
      return bar && !holds(bar, it)
    })
    if (hidden.length) {
      const more = hidden.length > 1 ? ` and ${hidden.length - 1} more` : ''
      doubt('hidden', `${quoted(hidden[0].words)}${more}, under a bar that stays: make the screen taller to show it`)
    }
  })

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
  check('the size of the letters', () => {
    for (const { it, words, whole } of texts) {
      const size = sizeOf(it, styleOf(it))
      if (size < 10.95 && !closest(it, 'sup, sub')) {
        const points = round(size)
        tell('small_text', `${points}${kindOf(it)}`, it, whole, () => `${quoted(words)} is ${points} points: 11 is the least`, 'of its kind')
      }
    }
  })

  // ---- letters the page doesn't bring ----

  // Each device has its own for them, so the page plays in others than its picture has.
  check("letters the page doesn't bring", () => {
    const brought = bringing()
    const lent = new Map()
    const lend = (it) => {
      const [first] = /^(?:"[^"]*"|[^,]+)/.exec(styleOf(it).fontFamily) ?? []
      const family = first?.replaceAll('"', '').trim()
      if (!family || brought.has(family.toLowerCase())) return
      const one = lent.get(family) ?? { count: 0, kinds: new Set() }
      one.count++
      one.kinds.add(kindOf(it))
      lent.set(family, one)
    }
    for (const { it } of texts) lend(it)
    for (const it of all('input, textarea, select')) {
      if (known.get(it)?.shows && says.test(it.value || attr(it, 'placeholder') || '')) lend(it)
    }
    if (lent.size) {
      const most = [...lent].sort(([, one], [, other]) => other.count - one.count).slice(0, 3)
      const each = most.map(([family, { count, kinds }]) => {
        const more = kinds.size > 3 ? ' and more' : ''
        return `${quoted(family)}, ${count} ${count > 1 ? 'texts' : 'text'} (${[...kinds].slice(0, 3).join(', ')}${more})`
      })
      remarks.push(
        `letters the page doesn't bring: ${each.join('; ')}. Each device draws them with its own, not as in this picture: ` +
          "put the font in `assets/`, or link one of Google's",
      )
    }
  })

  // ---- pictures, fields and what is pressed past the edge, and the bottom ----

  const EDGES = 'what ends past an edge'
  /** The box that cuts this one where the screen ends, when none that it is in scrolls. */
  const endsIn = (it, box) => {
    let by = null
    for (let link = known.get(it).within; link; link = link.up) {
      if (link.scrollY) return null
      if (link.cutY && box.top < link.box.bottom - 2 && box.bottom > link.box.bottom + 1) by ??= link
    }
    return by && by.box.bottom > H - 2 && by.box.bottom < H + 2 ? by : null
  }
  check(EDGES, () => {
    for (const it of elements) {
      const { box, shows, style } = known.get(it)
      // The words of a link may end where its box doesn't.
      const button = matches(it, PRESSED) && drawn(style) && style.display !== 'inline'
      if (!shows || !(button || matches(it, 'img, video, canvas, svg, button, input, select, textarea, iframe'))) continue
      if (parentOf(it) && closest(parentOf(it), 'svg')) continue
      const part = shownPart(it, box)
      if (!empty(part)) anything = true
      if (closest(it, '[aria-hidden="true"]')) continue
      if (known.get(it).within) {
        const by = button && !half && !empty(part) ? endsIn(it, box) : null
        if (by) half = { words: textOf(it).trim() || nameOf(it, it), it: by.it }
        continue
      }
      const right = box.left >= 0 && box.left < W - 1 && box.right > W + 8
      const left = button && box.right <= W && box.right > 1 && box.left < -8
      if ((right || left) && box.top < H && !empty(box)) {
        const past = `${Math.round(right ? box.right - W : -box.left)} points past the ${right ? 'right' : 'left'} edge`
        tell('overflow', `edge${kindOf(it)}`, it, box, () => `${button ? nameOf(it, it) : `this ${tagOf(it)}`} goes ${past}`, 'like it')
      }
      if (box.bottom > H + 1 && box.top > 0 && !empty(box) && (!lowest || box.bottom > lowest.box.bottom)) {
        const placed = style.position === 'absolute'
        // Two or three points less of a button placed by hand is nothing to see.
        const cut = placed ? button && box.bottom > H + 3 : !matches(it, 'svg, canvas')
        if (cut) lowest = { it, box, words: '', button }
      }
      if (matches(it, 'input') && it.value && it.scrollWidth > it.clientWidth + 2 && styleOf(it).textOverflow === 'clip') {
        tell('cut_text', kindOf(it), it, box, () => `${quoted(String(it.value))} doesn't fit in its field`, 'like it')
      }
    }
    if (lowest && !(half && holds(half.it, lowest.it))) {
      const { it, box } = lowest
      const to = `${Math.ceil(box.bottom)} points, and the screen ends at ${H}`
      const last = lowest.words ? ` (${quoted(lowest.words)})` : ''
      if (lowest.button && box.top < H - 1) {
        const cut = `${Math.ceil(box.bottom - H)} of its ${Math.round(box.bottom - box.top)} points are below`
        remarks.push(`${nameOf(it, it)} (${selectorOf(it)}) is cut where the screen ends: ${cut}. Move it up, or make the screen taller`)
      } else {
        remarks.push(`the page goes on below to ${to}${last}: fine if you meant it. If all of it matters, make the screen taller`)
      }
    }
    // A box that scrolls says by itself that there is more: only one that doesn't is told of.
    if (half) {
      remarks.push(
        `${selectorOf(half.it)} is cut where the screen ends, at ${quoted(half.words)}, and doesn't scroll when somebody plays it: ` +
          '`overflow-y: auto` if it goes on, a taller screen if all of it matters',
      )
    }
  })

  // ---- things to press ----

  const OPENED = 'dialog, [popover], ' + ['dialog', 'alertdialog', 'menu', 'listbox', 'tooltip'].map((r) => `[role="${r}"]`)
  /** Something else is over it, where a finger would land. What opens over a page on purpose isn't told. */
  const covered = (it, main, labels, part) => {
    const at = (x, y) => {
      const [px, py] = [part.left + (part.right - part.left) * x, part.top + (part.bottom - part.top) * y]
      const top = topAt(px, py)
      const own = !top || [it, main, ...labels].some((mine) => holds(mine, top) || holds(top, mine))
      return own ? null : { top, stack: stackAt(px, py) }
    }
    const middle = at(0.5, 0.5)
    const around = [at(0.2, 0.25), at(0.8, 0.25), at(0.2, 0.75), at(0.8, 0.75)]
    if (!middle || around.filter(Boolean).length < 2) return
    const over = middle.stack.slice(0, middle.stack.indexOf(main))
    const sheet = over.some((other) => {
      const box = boxOf(other)
      return box.right - box.left > W / 2 && box.bottom - box.top > H / 3
    })
    if (sheet || closest(middle.top, OPENED) || barOver(middle.top)) return
    let cover = middle.top
    while (parentOf(cover) && !holds(parentOf(cover), it)) cover = parentOf(cover)
    const name = nameOf(it, main)
    if (matches(cover, PRESSED) || find(cover, PRESSED)) {
      doubt('covered', `${name}, under ${selectorOf(cover)}: fine if that opens over it`)
      return
    }
    tell('covered', kindOf(main), it, part, () => `${name} can't be pressed: ${selectorOf(cover)} is over it`, 'like it')
  }
  const uneven = new Set()
  /** One line of words, alone in its button and in the middle of its width, that is clearly over or under the middle. */
  const level = (it, main, style, box) => {
    const tall = box.bottom - box.top
    if (tall < 30 || tall > 90 || box.bottom > H - 2 || known.get(main)?.turned || !drawn(style)) return
    const own = texts.filter((text) => holds(main, text.it))
    if (own.length !== 1 || own[0].boxes.length !== 1 || uneven.has(kindOf(main)) || uneven.size > 4) return
    const things = [...findAll(main, '*')].some(
      (part) => matches(part, 'img, svg, canvas, video, input') || (!holds(part, own[0].it) && drawn(styleOf(part))),
    )
    const added = ['::before', '::after'].some((pseudo) => !/^(none|normal)$/.test(getComputedStyle(main, pseudo).content))
    if (things || added) return
    const [line] = own[0].boxes
    const aside = (line.left + line.right - box.left - box.right) / 2
    const off = (line.top + line.bottom - box.top - box.bottom) / 2
    if (Math.abs(aside) > 4 || Math.abs(off) <= Math.max(5, tall * 0.12)) return
    uneven.add(kindOf(main))
    const where = `${Math.round(Math.abs(off))} points ${off < 0 ? 'above' : 'below'} the middle of its button`
    remarks.push(`${nameOf(it, main)} stands ${where} (${selectorOf(main)}): fine if you meant it`)
  }
  check('the size of what is pressed', () => {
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
      check('what lies over a button', () => covered(it, main, labels, part))
      check('the words in the middle of a button', () => level(it, main, style, box))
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
      const say = () => `${nameOf(it, main)} is ${wide} by ${tall} points to press: ${press} by ${press} is the least here`
      tell('small_target', `${kindOf(main)}${Math.round(tall / 4)}`, it, box, say, 'like it')
    }
  })

  // ---- room that nothing uses ----

  /** Whether all there is to see was looked for. */
  const isRead = () => !missed.has(WORDS) && !missed.has(EDGES)
  check('the lower half of the screen', () => {
    /** What goes along the bottom of every screen says nothing of this one. */
    const tabs = elements.filter((it) => {
      const { style, box } = known.get(it)
      const stays = /^(fixed|absolute|sticky)$/.test(style.position) || matches(it, 'nav, footer, [role="tablist"]')
      if (!stays || box.bottom < H - 40 || box.top < H * 0.75 || box.right - box.left < W / 2) return false
      return findAll(it, PRESSED).length > 1
    })
    const ends = [...texts.map(({ it, whole }) => ({ it, box: whole }))]
    for (const it of elements) {
      const { style, box, shows } = known.get(it)
      const tall = box.bottom - box.top
      const thing = matches(it, 'img, video, canvas, svg, button, input, select, textarea, iframe')
      if (shows && it !== body && (thing || (tall > 7 && tall < H / 2 && drawn(style)))) ends.push({ it, box: shownPart(it, box) })
    }
    const end = Math.max(
      0,
      ...ends.filter(({ it, box }) => !empty(meet(box, FRAME)) && !tabs.some((bar) => holds(bar, it))).map(({ box }) => box.bottom),
    )
    if (isRead() && anything && !lowest && end <= H / 2 && H > 300) {
      const share = Math.round((1 - end / H) * 100)
      remarks.push(`the lower ${share} % of the screen is empty: the last thing ends at ${Math.round(end)} of ${H} points. Fine if you meant it`)
    }
  })

  // ---- colours ----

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
  const letGo = check('what lets a press through', () => {
    const sheets = [...document.adoptedStyleSheets]
    const touch = new CSSStyleSheet()
    touch.replaceSync('*, *::before, *::after { pointer-events: auto !important }')
    document.adoptedStyleSheets = [...sheets, touch]
    return () => {
      document.adoptedStyleSheets = sheets
    }
  })
  try {
    check('the contrast of the words', () => {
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
    })

    // ---- words over words ----

    /** Where the letters are in a line: it is taller than they are. */
    const letters = (box) => {
      const air = (box.bottom - box.top) * 0.22
      return { left: box.left + 1, right: box.right - 1, top: box.top + air, bottom: box.bottom - air }
    }
    const flowOf = (it) => (it instanceof SVGElement ? (closest(it, 'text') ?? it) : blockOf(it))
    check('words over words', () => {
      const spots = []
      for (const text of texts) {
        const { turned, opacity } = known.get(text.it)
        const askew = text.it instanceof SVGElement && Math.abs(text.it.getScreenCTM?.()?.b ?? 0) > 0.02
        if (turned || askew || opacity < 0.3 || closest(text.it, '[aria-hidden="true"]')) continue
        for (const box of text.boxes.map((box) => letters(meet(box, FRAME)))) {
          if (!empty(box) && spots.length < 3000) spots.push({ ...text, box })
        }
      }
      spots.sort((a, b) => a.box.top - b.box.top)
      spots.forEach((one, index) => {
        for (let next = index + 1; next < spots.length && spots[next].box.top < one.box.bottom - 2.5; next++) {
          const other = spots[next]
          const both = meet(one.box, other.box)
          if (both.right - both.left < 3 || both.bottom - both.top < 2.5 || flowOf(one.it) === flowOf(other.it)) continue
          const stack = stackAt((both.left + both.right) / 2, (both.top + both.bottom) / 2)
          const at = [one, other].map(({ it }) => stack.findIndex((found) => found === it || holds(it, found)))
          if (at.includes(-1)) continue
          // Something between the two hides the one below: a card, a sheet.
          const between = stack.slice(Math.min(...at), Math.max(...at)).some((found) => {
            const layers = paint(found)
            return !layers || layers.some((layer) => layer.every((c) => c[3] > 0.6))
          })
          if (between) continue
          const say = () => `${quoted(one.words)} and ${quoted(other.words)} are one over the other`
          tell('text_over_text', `${kindOf(one.it)} ${kindOf(other.it)}`, other.it, both, say, 'like it')
        }
      })
    })

    // ---- what is under a point ----

    const underPoint = ([x, y]) => {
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
    }
    const under = ask.points.map((point) => check('what is under a point', () => underPoint(point), null))

    if (!anything && isRead()) {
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
      missed: [...missed].map(([what, why]) => `${what}, which the engine's browser couldn't check (${why})`),
      unsure: [...unsure.values()],
      remarks,
      under,
    }
  } finally {
    letGo?.()
    // The picture of a screen no window is as large as is cut out of the page, and ends where the page does: a page
    // shorter than its screen still fills it.
    if (ask.grow) {
      root.style.setProperty('min-width', `${W}px`, 'important')
      root.style.setProperty('min-height', `${H}px`, 'important')
    }
  }
}
