import { isValidElement } from 'react'
import { Pressable } from '@/components/ui/Pressable'

/**
 * The name a shared part gives itself, for styles: `data-iii-part`, from the
 * list in `@iii-dev/console-ui/part-names`. Spread it before the caller's own
 * props, so a part built from another one (a chip is a badge) can say its own.
 *
 * `render` is for triggers and close buttons: drawn as another part they are
 * that part ("button"). They only name themselves when they are drawn by
 * themselves, as a plain element or as a `Pressable`, which has no look.
 */
export function part(name: string, render?: unknown) {
  return !render || isPlain(render) ? { 'data-iii-part': name } : undefined
}

function isPlain(render: unknown) {
  if (!isValidElement(render)) return false
  return typeof render.type === 'string' || render.type === Pressable
}

const TONES: Record<string, string> = {
  ok: 'success',
  warn: 'warning',
  alert: 'danger',
}

/** `data-tone` in the words chips and badges use, whatever a part calls it. */
export function tone(name: string) {
  return { 'data-tone': TONES[name] ?? name }
}
