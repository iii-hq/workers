/**
 * Sentence (catalogue 5): words and gaps the person fills, in one text that wraps; and catalogue 8's: words in a tone, and
 * a number that goes up and down in place. The editor of a gap is the script's: `select` says which.
 */

import { type CSSProperties, type KeyboardEvent, type ReactNode, useContext } from 'react'
import { catalog, type Json } from '../host/catalog'
import { common, Icon, ItemContext, subscribed, toneColor, useFire, WideContext } from './core'
import type { NodeComponent, NodeProps } from './node'

interface Slot {
  id?: string
  text: string
  label?: string
  tone?: string
  step?: boolean
  min?: boolean
  max?: boolean
}

/** The parts drawn, each with whether a space goes before it. */
export function partsOf(raw: Json): { part: string | Slot; space: boolean }[] {
  const out: { part: string | Slot; space: boolean }[] = []
  const ids = new Set<string>()
  let before = ''
  for (const e of (Array.isArray(raw) ? raw : []).slice(0, catalog.limits.maxSentenceParts)) {
    let part: string | Slot
    if (typeof e === 'string') part = e.replace(/[\r\n\t]/g, ' ')
    else {
      const slot = e as unknown as Slot
      if (!slot || typeof slot !== 'object' || typeof slot.text !== 'string') continue
      if (slot.id !== undefined && (typeof slot.id !== 'string' || ids.has(slot.id))) continue
      if (slot.id === undefined && slot.tone === undefined && !('tone' in slot) && !slot.text) continue
      if (slot.id) ids.add(slot.id)
      part = { ...slot, text: slot.text.replace(/[\r\n\t]/g, ' ') || '…' }
    }
    const text = typeof part === 'string' ? part : part.text
    if (!text) continue
    out.push({ part, space: before !== '' && !before.endsWith('(') && !/^[.,;:!?)]/.test(text) })
    before = text
  }
  return out
}

const HEIGHTS: Record<string, number> = {
  ...{ body: 20, strong: 20, large: 24, small: 16, smallStrong: 16, micro: 14, heading: 22, title: 24, display: 32 },
  ...{ code: 18, codeSmall: 16, id: 18, idSmall: 16 },
}

function Sentence({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const wide = useContext(WideContext)
  const inRow = useContext(ItemContext) !== null
  const parts = partsOf(p.raw('parts'))
  if (!parts.length) return null
  const role = p.en('role') ?? 'title'
  const live = subscribed(p, 'select') && !inRow
  const counts = subscribed(p, 'change') && !inRow
  const active = p.str('active')
  const own = HEIGHTS[role] ?? 24
  const steps = counts && parts.some(({ part }) => typeof part !== 'string' && part.id && part.step)
  // A chip is as tall as a pointer or a finger needs; the rows leave each gap a target of its own.
  const chip = Math.max(wide ? 28 : 44, own + 4)
  const row = live ? Math.max(wide ? 44 : 48, own) : steps ? chip + 4 : own
  const attrs = common(p, parent, `nui-sentence nui-t-${role}`, { lineHeight: `${row}px` })
  const text = parts
    .map(({ part, space }) => (space ? ' ' : '') + (typeof part === 'string' ? part : part.text))
    .join('')
  const pick = (id: string) => fire(p.node, 'select', [id])
  return (
    // biome-ignore lint/a11y/useSemanticElements: words with gaps in them, not a form's fields
    <div {...attrs} role="group" aria-label={attrs['aria-label'] ?? text}>
      {parts.map(({ part, space }, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: parts are positional
        <span key={i}>
          {space ? ' ' : null}
          {typeof part === 'string' ? (
            part
          ) : part.id && part.step && counts ? (
            <Stepper
              slot={part}
              height={chip}
              onStep={(by) => fire(p.node, 'change', [part.id as string, by])}
              onPick={live ? () => pick(part.id as string) : undefined}
            />
          ) : part.id && live ? (
            <button
              type="button"
              className="nui-sentence-slot"
              data-slot={part.id}
              data-active={part.id === active || undefined}
              aria-label={part.label ? `${part.text}, ${part.label}` : undefined}
              aria-pressed={part.id === active}
              onClick={(e) => {
                e.stopPropagation()
                pick(part.id as string)
              }}
            >
              {part.text}
            </button>
          ) : (
            <span className="nui-sentence-ink" style={part.id ? undefined : { color: toneColor(part.tone) }}>
              {part.text}
            </span>
          )}
        </span>
      ))}
    </div>
  )
}

/** A minus, the text and a plus on one chip that never breaks: one thing that goes up and down. */
function Stepper({
  slot,
  height,
  onStep,
  onPick,
}: {
  slot: Slot
  height: number
  onStep: (by: number) => void
  onPick?: () => void
}): ReactNode {
  const go = (by: number) => {
    if (!(by < 0 ? slot.min : slot.max)) onStep(by)
  }
  const onKeyDown = (e: KeyboardEvent) => {
    const by = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[e.key]
    if (by) go(by)
    else if (e.key === 'Enter' && onPick) onPick()
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  const sign = (by: number, name: string, off: boolean | undefined) => (
    <button
      type="button"
      tabIndex={-1}
      className="nui-sentence-sign"
      style={{ width: height, height }}
      aria-label={by < 0 ? 'Less' : 'More'}
      disabled={off === true}
      onClick={(e) => {
        e.stopPropagation()
        go(by)
      }}
    >
      <Icon name={name} size={16} />
    </button>
  )
  const box: CSSProperties = { height, borderRadius: height / 3 }
  return (
    <span
      className="nui-sentence-step"
      data-slot={slot.id}
      style={box}
      role="spinbutton"
      tabIndex={0}
      aria-label={slot.label ?? slot.text}
      aria-valuetext={slot.text}
      onKeyDown={onKeyDown}
    >
      {sign(-1, 'minus', slot.min)}
      {/* biome-ignore lint/a11y/noStaticElementInteractions: Enter on the chip does the same */}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: Enter on the chip does the same */}
      <span
        className="nui-sentence-ink"
        onClick={
          onPick
            ? (e) => {
                e.stopPropagation()
                onPick()
              }
            : undefined
        }
      >
        {slot.text}
      </span>
      {sign(1, 'plus', slot.max)}
    </span>
  )
}

export const SENTENCE_COMPONENTS: Record<string, NodeComponent> = { Sentence }
