/** A part of a page that a person held: what to call it, where it is, and what an agent is told of it. */

import type { Picked } from './api'
import { addressOf, fenced, oneLine, quoted, short } from './format'

export interface Held {
  name: string
  /** Its name is the page's own words, and not ours for what it is. */
  named: boolean
  selector: string
  /** What Copy takes where the page doesn't say. Empty: the worker told its beginning alone. */
  text: string
  tag: string
  html: string
  bounds: Picked['bounds']
  /** Where the finger was, on the page. */
  x: number
  y: number
}

const KINDS: Record<string, string> = {
  img: 'A picture',
  svg: 'A picture',
  picture: 'A picture',
  canvas: 'A picture',
  video: 'A video',
  button: 'A button',
  a: 'A link',
  input: 'A field',
  textarea: 'A field',
  select: 'A list to choose from',
  option: 'A choice',
}

/** More tags than these in it: it is a place with things in it, whose words together say nothing. */
const MANY = 4

/** How the worker ends what it cut: a part's text at 400 bytes, its code at 2,000, an attribute at 300. */
const CUT = '… [truncated]'
const isCut = (text: string): boolean => text.endsWith(CUT)
/** What there is of it, without the worker's own words. */
const uncut = (text: string): string => (isCut(text) ? text.slice(0, -CUT.length) : text)

const CHARACTERS: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', nbsp: ' ' }
/** The worker takes a part's text from its code, where these are written so. */
const decoded = (text: string): string => text.replace(/&(amp|lt|gt|quot|nbsp);/g, (_, name) => CHARACTERS[name] ?? '')

export function heldOf(e: Picked, x: number, y: number): Held {
  const { id, alt, title, placeholder, src } = e.attributes
  const text = decoded(e.text)
  const fields = withoutWritten(e.html)
  // What somebody wrote in it is no name for it, nor for what it is in; nor are all the choices of a list.
  const isNoName = (e.html.match(/<[a-z]/gi)?.length ?? 0) > MANY || fields.found || /<select\b/i.test(e.html)
  const words = e.attributes['aria-label'] || alt || (isNoName ? '' : text) || title || placeholder || ''
  const line = oneLine(uncut(words))
  const name = e.attributes.class?.split(/\s+/).find(Boolean)
  const all = text || words || src || e.html
  return {
    name: line ? short(line, 80) : (KINDS[e.tag] ?? (fields.isOne ? 'A field' : 'A part of the page')),
    named: line !== '',
    selector: `${e.tag}${id ? `#${id}` : name ? `.${name}` : ''}`,
    text: isCut(e.html) || isCut(all) ? '' : all,
    tag: e.tag,
    html: e.html,
    bounds: e.bounds,
    x,
    y,
  }
}

/** Its place in a picture of `width` by `height` px of the page, as a fraction of it; null: it is out of view. */
export function markOf(held: Held, width: number, height: number): [number, number, number, number] | null {
  if (!held.bounds || !(width > 0 && height > 0)) return null
  const [x, y, w, h] = held.bounds
  const left = Math.max(0, x)
  const top = Math.max(0, y)
  const right = Math.min(width, x + w)
  const bottom = Math.min(height, y + h)
  if (right <= left || bottom <= top) return null
  return [left / width, top / height, (right - left) / width, (bottom - top) / height]
}

/** A tag from its name to its end (a `>` in a value is none), or a comment. */
const TAG = /<!--[\s\S]*?(?:-->|$)|<(\/?)([a-z][^\s<>"/]*)((?:[^">]|"[^"]*(?:"|$))*)>?/gi
/** Nothing is in these: what comes after one is beside it. */
const VOID = /^(?:area|base|br|col|embed|hr|img|input|link|meta|source|track|wbr)$/
/** What is typed is in these: the choices of a list can be somebody's own, such as tags. */
const WRITTEN_IN = /^(?:textarea|select|datalist|optgroup|option)$/
/** What the worker's steps take for a field too; `contenteditable="false"` is what stays as it is within an editor. */
const WRITTEN =
  /\s(?:contenteditable="|aria-haspopup="listbox"|role="[^"]*\b(?:textbox|searchbox|combobox|spinbutton|listbox|slider)\b)/i
/**
 * A field that a site makes itself: such a name has a hyphen. What is right in
 * it is written, and what is in its parts may be its label.
 */
const isOwnField = (tag: string): boolean =>
  tag.includes('-') && /input|field|editor|text-?area|text-?box|combo-?box/.test(tag)

/** Whether its `value` is what somebody wrote: a button's is its name. */
const isValued = (tag: string, attributes: string): boolean =>
  tag.includes('-') || tag === 'option' || (tag === 'input' && !/\stype="(?:submit|button|reset)"/i.test(attributes))

const withoutValue = (tag: string): string =>
  tag.replace(/([^\s"=]+)="[^"]*(?:"|$)/g, (whole, name: string) =>
    name.toLowerCase() === 'value' ? 'value="…"' : whole,
  )

/**
 * `html` without what is written in its fields; whether something was, and
 * whether it is a field itself. The worker gives it as the page has it, and it
 * may end anywhere. That it is a part of what somebody writes in, it doesn't
 * tell.
 */
function withoutWritten(html: string): { html: string; found: boolean; isOne: boolean } {
  let out = ''
  let from = 0
  let found = false
  let isOne = false
  /** Of each element that is open, whether it is a site's own field. */
  const open: boolean[] = []
  /** The field that all until its end is written in, and how many of its name are open. */
  let field: { tag: string; open: number } | null = null
  const text = (to: number) => {
    const isWritten = (field !== null || open[open.length - 1] === true) && html.slice(from, to).trim() !== ''
    out += isWritten ? '…' : html.slice(from, to)
    found ||= isWritten
    from = to
  }
  for (const m of html.matchAll(TAG)) {
    const [whole, closes, name = '', attributes = ''] = m
    const tag = name.toLowerCase()
    if (field) {
      if (tag !== field.tag) continue
      field.open += closes ? -1 : 1
      if (field.open > 0) continue
    }
    text(m.index)
    field = null
    out += !closes && isValued(tag, attributes) ? withoutValue(whole) : whole
    from = m.index + whole.length
    if (closes) open.pop()
    if (closes || !tag || VOID.test(tag)) continue
    const isOwn = isOwnField(tag)
    open.push(isOwn)
    if (WRITTEN_IN.test(tag) || WRITTEN.test(attributes)) field = { tag, open: 1 }
    if (m.index === 0) isOne = isOwn || field !== null
  }
  text(html.length)
  return { html: out, found, isOne }
}

/**
 * `html` without what its fields hold, which is the person's: some sites write
 * what is typed back into it, and hidden fields have a sign-in's tokens.
 */
export const unfilled = (html: string): string => withoutWritten(html).html

/**
 * What goes to the Chat: what is held, and what the person wants of it. The
 * page's words and its code are told from theirs: a name may be written to read
 * as a wish.
 */
export function toChange(url: string, tab: string, held: Held, wish: string): string {
  const name = held.named ? quoted(held.name) : `“${held.name}”`
  const what = `On ${quoted(addressOf(url))} (browser tab ${tab}), ${name} (${quoted(held.selector)})`
  const html = short(unfilled(held.html), 600)
  return `${what}:\n\n${wish || 'Change this: '}${html && `\n\nIts HTML on the page:\n\n${fenced(html, 'html')}`}`
}

/** FNV-1a of a text: tells it from others. */
function printOf(text: string): number {
  let print = 0x811c9dc5
  for (let i = 0; i < text.length; i++) print = Math.imul(print ^ text.charCodeAt(i), 0x01000193)
  return print
}

/**
 * The part on its page, whose code begins with `begins`: the one at the finger's
 * place, or, on a page that moved since, the first that is the same. The engine's
 * traces keep what is asked: the page's code isn't in it, only its length and a
 * print of it, which the page makes in the same way as {@link printOf}.
 */
const onPage = ({ x, y, tag }: Held, begins: string): string => {
  const all = `[document.elementFromPoint(${x}, ${y}), ...document.querySelectorAll(${JSON.stringify(tag)})]`
  const next = 'Math.imul(print ^ html.charCodeAt(i), 0x01000193)'
  const print = `(html) => { let print = 0x811c9dc5; for (let i = 0; i < html.length; i++) print = ${next}; return print }`
  // `find`: what an element's HTML is takes long on a large page, and the first one is most often it.
  const isIt = `(e) => e && printOf(e.outerHTML.slice(0, ${begins.length})) === ${printOf(begins)}`
  return `((printOf) => ${all}.find(${isIt}))(${print})`
}

/**
 * What the page is asked for the address of the link that is held: the worker
 * tells of the part alone, which may be inside of one, or hold the only one
 * there is.
 */
export function linkOf(held: Held): string {
  const only = `((all) => (all?.length === 1 ? all[0] : null))(e?.querySelectorAll('a[href]'))`
  return `((e) => (e?.closest('a[href]') ?? ${only})?.href ?? '')(${onPage(held, held.html.slice(0, 500))})`
}

/** The longest text that is copied: a phone's clipboard doesn't take much more. */
const MOST_COPIED = 200_000

/** The part's code, where the worker told all of it; else empty. */
export const codeOf = (held: Held): string => (isCut(held.html) ? '' : held.html)

/**
 * What the page is asked for a copy of the part, its words or its code: the
 * worker tells their beginning alone. Empty: it is gone, or too long. All that
 * is known of its code has to be the same, for a copy of another part looks like
 * this one's.
 */
export function copyOf(held: Held, what: 'text' | 'code'): string {
  const named = `['aria-label', 'alt', 'title', 'placeholder'].map((name) => e.getAttribute(name)).find(Boolean)`
  const text = `(e.innerText ?? e.textContent ?? '').trim() || ${named} || e.src || e.outerHTML`
  const all = `String(${what === 'code' ? 'e.outerHTML' : text})`
  const whole = `((all) => (all.length > ${MOST_COPIED} ? '' : all))(${all})`
  return `((e) => (e ? ${whole} : ''))(${onPage(held, uncut(held.html))})`
}
