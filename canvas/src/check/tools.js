// What `measure.js` works with. It reads a page through functions of its own, whatever the page has done to its elements.
//
// The browser is whichever the engine's machine has. What an older one doesn't have is missed where it is used, and
// costs only the check that does (`check` in `measure.js`): nothing is taken from it while these are made.
(() => {
  // An element's name can hide a property (<form><input name="id">), so those are read from the prototypes.
  const reads = (proto, name) => {
    const own = Object.getOwnPropertyDescriptor(proto, name)
    return (it) => {
      if (!own) throw new TypeError(`it has no ${name}`)
      return own.get.call(it)
    }
  }
  const calls = (proto, name) => {
    const does = proto[name]
    return (it, ...args) => {
      if (!does) throw new TypeError(`it has no ${name}`)
      return does.apply(it, args)
    }
  }
  const idOf = reads(Element.prototype, 'id')
  const tagOf = reads(Element.prototype, 'localName')
  const classOf = reads(Element.prototype, 'classList')
  const htmlOf = reads(Element.prototype, 'outerHTML')
  const childrenOf = reads(Element.prototype, 'children')
  const parentOf = reads(Node.prototype, 'parentElement')
  const nodesOf = reads(Node.prototype, 'childNodes')
  const textOf = reads(Node.prototype, 'textContent')
  const rectOf = calls(Element.prototype, 'getBoundingClientRect')
  const attr = calls(Element.prototype, 'getAttribute')
  const matches = calls(Element.prototype, 'matches')
  const closest = calls(Element.prototype, 'closest')
  const checkVisibility = calls(Element.prototype, 'checkVisibility')
  /** Whether it shows; undefined where nobody can be asked, before Chromium 105. Until 120 two of these had another name. */
  const showing = (it) =>
    Element.prototype.checkVisibility &&
    checkVisibility(it, {
      visibilityProperty: true,
      checkVisibilityCSS: true,
      opacityProperty: true,
      checkOpacity: true,
      contentVisibilityAuto: true,
    })
  const holds = calls(Node.prototype, 'contains')
  const find = calls(Element.prototype, 'querySelector')
  const findAll = calls(Element.prototype, 'querySelectorAll')
  const everyone = calls(Document.prototype, 'querySelectorAll')
  const all = (selector) => [...everyone(document, selector)]
  const stack = calls(Document.prototype, 'elementsFromPoint')
  const stackAt = (x, y) => stack(document, x, y)
  const top = calls(Document.prototype, 'elementFromPoint')
  const topAt = (x, y) => top(document, x, y)
  let zooms = null
  /** A box of this element, or of the words in it, as it is on the screen: before Chromium 128 one says it without `zoom`. */
  const onScreen = (it, box) => {
    zooms ??= !('currentCSSZoom' in Element.prototype) && all('*').some((other) => getComputedStyle(other).zoom !== '1')
    if (!zooms) return box
    let by = 1
    for (let at = it; at; at = parentOf(at)) by *= Number(getComputedStyle(at).zoom) || 1
    return { left: box.left * by, top: box.top * by, right: box.right * by, bottom: box.bottom * by }
  }
  const boxOf = (it) => onScreen(it, rectOf(it))
  const root = reads(Document.prototype, 'documentElement')(document)
  /** The families of letters the page brings, in small letters. One that broke isn't there. */
  const bringing = () => {
    const fonts = reads(Document.prototype, 'fonts')(document)
    // By its own prototype: `FontFaceSet` is no global in Chromium 149, nor in any before it.
    const faces = [...calls(Object.getPrototypeOf(fonts), 'values')(fonts)]
    const whole = faces.filter(({ status }) => status !== 'error')
    return new Set(whole.map(({ family }) => family.replace(/^["']|["']$/g, '').toLowerCase()))
  }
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

  let pixel = null
  const colours = new Map()
  /** Any colour CSS can say, as [red, green, blue, how opaque]. */
  const colour = (text) => {
    let rgba = colours.get(text)
    if (!rgba) {
      pixel ??= new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true })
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

  return {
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
  }
})()
