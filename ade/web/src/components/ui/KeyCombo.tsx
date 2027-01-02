/**
 * A shortcut as key caps, spelled for the reader's keyboard.
 *
 * Mac renders the glyphs adjacent the way the system does (⌘K); everywhere
 * else the words need a separator to read as a chord (ctrl + k).
 */

import { Fragment } from 'react'
import {
  formatBinding,
  type Platform,
  shortcutPlatform,
  THEN,
} from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import { Kbd } from './Kbd'

interface KeyComboProps {
  binding: string
  platform?: Platform
  className?: string
  capClassName?: string
  /** Flat caps with a hairline, for a list of keys. */
  framed?: boolean
  /** Selects by position: the stored chord ends in a digit but the shortcut
   *  fires for any of 1 to 9, so the last cap shows the whole range. */
  digitRange?: boolean
}

export function KeyCombo({
  binding,
  platform = shortcutPlatform(),
  className,
  capClassName,
  framed,
  digitRange = false,
}: KeyComboProps) {
  const formatted = formatBinding(binding, platform)
  const last = formatted.at(-1)
  const caps =
    digitRange && last !== undefined && /^[1-9]$/.test(last)
      ? [...formatted.slice(0, -1), `${last}–9`]
      : formatted
  const mac = platform === 'mac'
  return (
    <span className={cn('inline-flex items-center gap-1', className)}>
      {caps.map((cap, index) =>
        cap === THEN ? (
          <span
            // biome-ignore lint/suspicious/noArrayIndexKey: position is the identity
            key={`then-${index}`}
            className="px-0.5 text-meta text-ink-ghost"
          >
            {THEN}
          </span>
        ) : (
          // biome-ignore lint/suspicious/noArrayIndexKey: a chord can repeat a cap and position is the identity
          <Fragment key={`${cap}-${index}`}>
            <Kbd framed={framed} className={capClassName}>
              {cap}
            </Kbd>
            {!mac && index < caps.length - 1 && caps[index + 1] !== THEN ? (
              <span aria-hidden className="text-meta text-ink-ghost">
                +
              </span>
            ) : null}
          </Fragment>
        ),
      )}
    </span>
  )
}
