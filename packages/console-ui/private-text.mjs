/**
 * A personal detail that stays covered until somebody points at it. Shared by
 * the Console and injected worker UI: `@iii-dev/console-ui/private-text`
 * bundles with the page, so an older Console shows it the same way. It brings
 * its own inline styles, since a worker's stylesheet doesn't know it.
 */
/*! The made-up text in private-text is from T3 Code (https://github.com/pingdotgg/t3code).
MIT License. Copyright (c) 2026 T3 Tools Inc.
Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense,
and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions: The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS
OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE. */

import { createElement, Fragment, useState, useSyncExternalStore } from 'react'

const ALPHABET = 'abcdefghjkmnpqrstuvwxyz23456789'

// New with every page: without it, trying out every IP address finds the one
// that gives a certain made-up text. Some WebViews have no `getRandomValues`.
const SALT =
  globalThis.crypto?.getRandomValues?.(new Uint32Array(1))[0] ?? Math.floor(Math.random() * 2 ** 32)

/**
 * Made-up text in the shape of `value`: as long, with its `@`, dots and
 * dashes. A blur alone can be read, so nothing real is ever under one. The
 * same value gives the same text for as long as the page lives.
 */
export function madeUpText(value) {
  let state = 0x811c9dc5 ^ SALT
  for (let index = 0; index < value.length; index += 1) {
    state ^= value.charCodeAt(index)
    state = Math.imul(state, 0x01000193)
  }
  const next = () => {
    state = Math.imul(state ^ (state >>> 13), 0x85ebca6b)
    state = Math.imul(state ^ (state >>> 16), 0xc2b2ae35)
    return ALPHABET[Math.abs(state) % ALPHABET.length]
  }
  return Array.from(value, (char) => (/[\s@.\-_:/+]/.test(char) ? char : next())).join('')
}

const BROADCAST = 'data-broadcast'
const isBroadcasting = () => document.documentElement.hasAttribute(BROADCAST)
function subscribeBroadcast(onChange) {
  const observer = new MutationObserver(onChange)
  observer.observe(document.documentElement, { attributeFilter: [BROADCAST] })
  return () => observer.disconnect()
}

const BOX = {
  display: 'inline-grid',
  minWidth: 0,
  maxWidth: '100%',
  // A grid's own baseline would push the line it stands in apart.
  verticalAlign: 'bottom',
  textAlign: 'left',
}
// What the browser and a page's own `button` rules would add to the text.
const BARE = {
  margin: 0,
  minHeight: 0,
  padding: 0,
  border: 0,
  borderRadius: 2,
  background: 'none',
  color: 'inherit',
  font: 'inherit',
  letterSpacing: 'inherit',
  cursor: 'pointer',
  // Inside the box: a parent that cuts its text off would cut the focus ring.
  outlineOffset: -2,
}
// One grid cell for both texts: showing the real one never makes the box
// narrower, or it would slip from under the pointer and flicker.
const CELL = { gridArea: '1 / 1', minWidth: 0 }
const ONE_LINE = { overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }
const COVER = { ...CELL, ...ONE_LINE, userSelect: 'none', WebkitUserSelect: 'none' }
const REAL = { ...CELL, userSelect: 'text', WebkitUserSelect: 'text' }
const FOR_READERS = {
  position: 'absolute',
  width: 1,
  height: 1,
  margin: -1,
  overflow: 'hidden',
  clipPath: 'inset(50%)',
  whiteSpace: 'nowrap',
}

/**
 * A personal detail (an account's email, an address, a phone number), covered
 * until the pointer is on it, so it isn't in every screenshot. A tap, a click
 * or Enter keeps it shown until the next one. The real text is only in the
 * page while it shows. In broadcast mode nothing shows it.
 */
export function PrivateText({ value, what, nested = false, shown: held = false, className }) {
  const [hovered, setHovered] = useState(false)
  const broadcasting = useSyncExternalStore(subscribeBroadcast, isBroadcasting, () => false)
  // The value it was kept shown for: another one starts covered.
  const [keptFor, setKeptFor] = useState(null)
  if (keptFor !== null && (broadcasting || keptFor !== value)) setKeptFor(null)
  const kept = !broadcasting && (held || keptFor === value)
  // One careless move of the pointer would show it to everybody watching.
  const shown = !broadcasting && (hovered || kept)
  const cover = createElement(
    'span',
    {
      'aria-hidden': true,
      style: shown ? { ...COVER, visibility: 'hidden' } : { ...COVER, filter: 'blur(4px)' },
    },
    madeUpText(value),
  )
  const real = shown
    ? createElement(
        'span',
        {
          title: value,
          // All of it when kept: a finger gets no tooltip for the rest.
          style: kept ? { ...REAL, whiteSpace: 'normal', wordBreak: 'break-all' } : { ...REAL, ...ONE_LINE },
        },
        value,
      )
    : null
  const props = {
    'data-private': shown ? 'shown' : 'hidden',
    className,
    // A finger has no hover: its tap is the click.
    onPointerEnter: (event) => setHovered(event.pointerType !== 'touch'),
    onPointerLeave: () => setHovered(false),
  }
  if (nested) {
    return createElement(
      'span',
      { ...props, style: BOX },
      cover,
      real,
      shown ? null : createElement('span', { style: FOR_READERS }, `${what} hidden`),
    )
  }
  return createElement(
    'button',
    {
      ...props,
      type: 'button',
      style: { ...BARE, ...BOX },
      'aria-label': broadcasting
        ? `${what} hidden in broadcast mode`
        : shown
          ? `${value} (${what})`
          : `Show ${what}`,
      'aria-pressed': kept,
      'aria-disabled': broadcasting || undefined,
      onClick: () => setKeptFor(kept || broadcasting ? null : value),
    },
    cover,
    real,
  )
}

const isWordChar = (char) => char !== undefined && /[\w-]/.test(char)

/** Where `value` stands in `text` by itself: a host called `mac` is not in
 *  "machine". -1 when nowhere. */
export function indexOfWord(text, value, from = 0) {
  for (let start = text.indexOf(value, from); start >= 0; start = text.indexOf(value, start + 1)) {
    const end = start + value.length
    const cutBefore = isWordChar(text[start - 1]) && isWordChar(value[0])
    const cutAfter = isWordChar(text[end]) && isWordChar(value.at(-1))
    if (!cutBefore && !cutAfter) return start
  }
  return -1
}

/** Each part of a text, the hidden ones covered by themselves. */
function draw(parts, { what, nested, shown }) {
  const seen = new Map()
  return parts.map(({ text, hidden }) => {
    // By what it says, so one that is shown stays so when the words change.
    const count = seen.get(text) ?? 0
    seen.set(text, count + 1)
    const key = `${text} ${count}`
    return hidden
      ? createElement(PrivateText, { key, value: text, what, nested, shown })
      : createElement(Fragment, { key }, text)
  })
}

/** A sentence with personal details in it, each covered by itself. */
export function PrivateSentence({ text, values, ...how }) {
  const parts = []
  let at = 0
  while (at < text.length) {
    const next = values
      .filter(Boolean)
      .map((value) => ({ value, start: indexOfWord(text, value, at) }))
      .filter(({ start }) => start >= 0)
      .sort((a, b) => a.start - b.start || b.value.length - a.value.length)[0]
    const end = next?.start ?? text.length
    if (end > at) parts.push({ text: text.slice(at, end), hidden: false })
    if (next) parts.push({ text: next.value, hidden: true })
    at = next ? end + next.value.length : end
  }
  return draw(parts, how)
}

// Not `git@github.com:org/repo`, which is the same for everybody. An address
// alone, `git@example.com`, is somebody's.
const EMAIL =
  /(?<![\p{L}\p{N}_.+%'-])(?!git@[\p{L}\p{N}.-]{1,190}(?::\S{0,200}(?:\/|\.git)|\/\S))[\p{L}\p{N}_.+%'-]{1,64}@[\p{L}\p{N}.-]{1,190}\.(?:xn--[a-z\d-]{2,59}|\p{L}{2,24})/giu

/** A text somebody else wrote, cut before and after each email in it. */
export function splitEmails(text) {
  const parts = []
  let at = 0
  for (const { 0: email, index } of text.matchAll(EMAIL)) {
    if (index > at) parts.push({ text: text.slice(at, index), hidden: false })
    parts.push({ text: email, hidden: true })
    at = index + email.length
  }
  if (at < text.length) parts.push({ text: text.slice(at), hidden: false })
  return parts
}

/** A text somebody else wrote (a commit message, a name), its emails covered. */
export function PrivateEmails({ text, ...how }) {
  return draw(splitEmails(text), { what: 'email', ...how })
}

/** The same for a tooltip or a control's name, which can't cover anything. */
export function withoutEmails(text) {
  return splitEmails(text)
    .map((part) => (part.hidden ? 'email hidden' : part.text))
    .join('')
}
