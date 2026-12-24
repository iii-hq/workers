import { Fragment, useState } from 'react'
import { useBroadcasting } from '@/lib/broadcast/store'
import { cn } from '@/lib/utils'
import { Pressable } from './Pressable'

/*
 * The made-up text is from T3 Code
 * (`apps/web/src/components/settings/RedactedSensitiveText.tsx`).
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
const ALPHABET = 'abcdefghjkmnpqrstuvwxyz23456789'

// New with every page: without it, trying out every IP address finds the one
// that gives a certain made-up text.
// Some WebViews have no `getRandomValues` (`lib/crypto-polyfill`).
const SALT =
  globalThis.crypto?.getRandomValues?.(new Uint32Array(1))[0] ??
  Math.floor(Math.random() * 2 ** 32)

/**
 * Made-up text in the shape of `value`: as long, with its `@`, dots and
 * dashes. A blur alone can be read, so nothing real is ever under one. The
 * same value gives the same text for as long as the page lives.
 */
export function madeUpText(value: string): string {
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
  return Array.from(value, (char) =>
    /[\s@.\-_:/]/.test(char) ? char : next(),
  ).join('')
}

export interface PrivateTextProps {
  value: string
  /** What it is, for a screen reader: "email", "IP address". */
  what: string
  /**
   * Inside a button or a link, which can't hold another control: it shows
   * while the pointer is on it and leaves the click to its parent.
   */
  nested?: boolean
  /** A control beside it shows it, for one that is `nested`: a finger and a
   *  keyboard have no pointer to put on it. */
  shown?: boolean
  className?: string
}

/**
 * A personal detail (an account's email, an address), covered until the
 * pointer is on it, so it isn't in every screenshot. A tap, a click or Enter
 * keeps it shown until the next one. The real text is only in the page while
 * it shows. In broadcast mode nothing shows it.
 */
export function PrivateText({
  value,
  what,
  nested = false,
  shown: held = false,
  className,
}: PrivateTextProps) {
  const [hovered, setHovered] = useState(false)
  const broadcasting = useBroadcasting()
  // The value it was kept shown for: another one starts covered.
  const [keptFor, setKeptFor] = useState<string | null>(null)
  if (keptFor !== null && (broadcasting || keptFor !== value)) setKeptFor(null)
  const kept = !broadcasting && (held || keptFor === value)
  // One careless move of the pointer would show it to everybody watching.
  const shown = !broadcasting && (hovered || kept)
  // One grid cell for both texts: showing the real one never makes the box
  // narrower, or it would slip from under the pointer and flicker.
  const text = (
    <>
      <span
        aria-hidden
        data-private-cover={shown ? undefined : ''}
        className={cn(
          'col-start-1 row-start-1 min-w-0 select-none truncate',
          shown ? 'invisible' : 'blur-xs',
        )}
      >
        {madeUpText(value)}
      </span>
      {shown ? (
        <span
          title={value}
          className={cn(
            'col-start-1 row-start-1 min-w-0 select-text',
            // All of it: a finger gets no tooltip for the rest.
            kept ? 'whitespace-normal break-all' : 'truncate',
          )}
        >
          {value}
        </span>
      ) : null}
    </>
  )
  const props = {
    'data-private': shown ? 'shown' : 'hidden',
    // A finger has no hover: its tap is the click.
    onPointerEnter: (event: React.PointerEvent) =>
      setHovered(event.pointerType !== 'touch'),
    onPointerLeave: () => setHovered(false),
  }
  const box = cn('inline-grid min-w-0 max-w-full text-left', className)
  if (nested) {
    return (
      <span {...props} className={box}>
        {text}
        {shown ? null : <span className="sr-only">{`${what} hidden`}</span>}
      </span>
    )
  }
  return (
    <Pressable
      {...props}
      aria-label={
        broadcasting
          ? `${what} hidden in broadcast mode`
          : shown
            ? `${value} (${what})`
            : `Show ${what}`
      }
      aria-pressed={kept}
      aria-disabled={broadcasting || undefined}
      className={cn('rounded-xs', box)}
      onClick={() => setKeptFor(kept || broadcasting ? null : value)}
    >
      {text}
    </Pressable>
  )
}

const isWordChar = (char: string | undefined) =>
  char !== undefined && /[\w-]/.test(char)

/** Where `value` stands in `text` by itself: a host called `mac` is not in
 *  "machine". -1 when nowhere. */
export function indexOfWord(text: string, value: string, from = 0): number {
  for (
    let start = text.indexOf(value, from);
    start >= 0;
    start = text.indexOf(value, start + 1)
  ) {
    const end = start + value.length
    const cutBefore = isWordChar(text[start - 1]) && isWordChar(value[0])
    const cutAfter = isWordChar(text[end]) && isWordChar(value.at(-1))
    if (!cutBefore && !cutAfter) return start
  }
  return -1
}

/** A sentence with personal details in it, each covered by itself. */
export function PrivateSentence({
  text,
  values,
  what,
  nested,
  shown,
}: {
  text: string
  values: readonly (string | null | undefined)[]
  what: string
  /** As for `PrivateText`; also in a live region, which would read a button. */
  nested?: boolean
  shown?: boolean
}) {
  const parts: { text: string; hidden: boolean; key: string }[] = []
  const seen = new Map<string, number>()
  const add = (part: string, hidden: boolean) => {
    // By what it says, so one that is shown stays so when the words change.
    const count = seen.get(part) ?? 0
    seen.set(part, count + 1)
    parts.push({ text: part, hidden, key: `${part} ${count}` })
  }
  let at = 0
  while (at < text.length) {
    const next = values
      .filter((value): value is string => Boolean(value))
      .map((value) => ({ value, start: indexOfWord(text, value, at) }))
      .filter(({ start }) => start >= 0)
      .sort((a, b) => a.start - b.start || b.value.length - a.value.length)[0]
    const end = next?.start ?? text.length
    if (end > at) add(text.slice(at, end), false)
    if (next) add(next.value, true)
    at = next ? end + next.value.length : end
  }
  return parts.map((part) =>
    part.hidden ? (
      <PrivateText
        key={part.key}
        value={part.text}
        what={what}
        nested={nested}
        shown={shown}
        className="align-bottom"
      />
    ) : (
      <Fragment key={part.key}>{part.text}</Fragment>
    ),
  )
}
