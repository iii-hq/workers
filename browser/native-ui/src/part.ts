/** A part of a page that a person held: what to call it, where it is, and what an agent is told of it. */

import type { Picked } from './api'
import { fenced, MOST_URL, short } from './format'

export interface Held {
  name: string
  selector: string
  /** What Copy takes. */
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
}

/** More tags than these in it: it is a place with things in it, whose words together say nothing. */
const MANY = 4

export function heldOf(e: Picked, x: number, y: number): Held {
  const { id, alt, title, placeholder } = e.attributes
  // What a long field holds is no name for it, nor for what it is in.
  const own = (e.html.match(/<[a-z]/gi)?.length ?? 0) > MANY || /<textarea/i.test(e.html) ? '' : e.text
  const words = e.attributes['aria-label'] || alt || own || title || placeholder || ''
  const name = e.attributes.class?.split(/\s+/).find(Boolean)
  return {
    name: words ? short(words, 80) : (KINDS[e.tag] ?? 'A part of the page'),
    selector: `${e.tag}${id ? `#${id}` : name ? `.${name}` : ''}`,
    text: e.text || words || e.attributes.src || e.html,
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

/** A tag from its name to its end: a `>` in a value is none. */
const TAG = '(?:[^">]|"[^"]*(?:"|$))*'
/** Also the fields that a site makes itself: their names have a hyphen. */
const FIELD = new RegExp(`<(?:input\\b|[a-z][^\\s<>"/]*-)${TAG}`, 'gi')
const TEXTAREA = new RegExp(`(<textarea\\b${TAG}>)[^<]+`, 'gi')

/**
 * `html` without what its fields hold, which is the person's: some sites write
 * what is typed back into it, and hidden fields have a sign-in's tokens. The
 * worker gives it as the page has it, and it may end anywhere. A button's
 * `value` is its name.
 */
export function unfilled(html: string): string {
  return html
    .replace(FIELD, (tag) =>
      /\stype="(?:submit|button|reset)"/i.test(tag)
        ? tag
        : tag.replace(/([^\s"=]+)="[^"]*(?:"|$)/g, (whole, name: string) =>
            name.toLowerCase() === 'value' ? 'value="…"' : whole,
          ),
    )
    .replace(TEXTAREA, '$1…')
}

/** What goes to the Chat: what is held, and what the person wants of it. The page's code is told from their words. */
export function toChange(url: string, tab: string, held: Held, wish: string): string {
  const what = `On ${short(url, MOST_URL)} (browser tab ${tab}), “${held.name}” (${held.selector})`
  const html = short(unfilled(held.html), 600)
  return `${what}:\n\n${wish || 'Change this: '}${html && `\n\nIts HTML on the page:\n\n${fenced(html, 'html')}`}`
}

/**
 * What the page is asked for the address of the link that is held: the worker
 * tells of the part alone, which may be inside of one, or hold the only one
 * there is. The part is the one at the finger's place, or, on a page that moved
 * since, the first that is the same.
 */
export function linkOf(held: Held): string {
  const { x, y, html } = held
  const all = `[document.elementFromPoint(${x}, ${y}), ...document.querySelectorAll(${JSON.stringify(held.tag)})]`
  // `find`: what an element's HTML is takes long on a large page, and the first one is most often it.
  const part = `${all}.find((e) => e?.outerHTML.startsWith(${JSON.stringify(html.slice(0, 500))}))`
  const only = `((all) => (all?.length === 1 ? all[0] : null))(e?.querySelectorAll('a[href]'))`
  return `((e) => (e?.closest('a[href]') ?? ${only})?.href ?? '')(${part})`
}
