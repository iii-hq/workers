/**
 * The effort as rising bars, for the trigger.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */

import { Zap as ZapIcon } from '@iii-workers/icons'
import type { CSSProperties } from 'react'
import type { ComposerControlSize } from './ComposerControl'
import { EFFORT_ORDER } from './lib/iii-models'
import { DEFAULT_VARIANT_CHOICE_ID } from './lib/model-options'
import type { ProviderOptionDescriptor } from './lib/types'

const GLYPH_HEIGHT_SM = 14
const GLYPH_HEIGHT_XS = 12
// Bars stop this far above the box's bottom, which puts their flat base on the text baseline.
const BASELINE_INSET = 2

type SelectDescriptor = Extract<ProviderOptionDescriptor, { type: 'select' }>

// Older servers offer Ultracode as a level. It changes the workflow, so it keeps its name.
// Max and Ultra sit above the bar scale. Default and Auto leave the level to the agent.
const NAMED_LEVELS = new Set([
  'ultracode',
  'max',
  'default',
  'auto',
  DEFAULT_VARIANT_CHOICE_ID,
  'ultra',
  'persistent',
])
const OFF_LEVELS = new Set(['off', 'none'])
// More bars than this no longer fit the glyph's height in whole pixels.
const MAX_BARS = 7

/**
 * Agents may list levels high to low: an off level last marks that order, or
 * two levels known by name the wrong way round. Off is the least in any case.
 */
function fromTheLeast(listed: SelectDescriptor['options']) {
  const off = listed.filter(({ id }) => OFF_LEVELS.has(id))
  const on = listed.filter(({ id }) => !OFF_LEVELS.has(id))
  const known = on
    .map(({ id }) => EFFORT_ORDER.indexOf(id))
    .filter((rank) => rank >= 0)
  const descending =
    OFF_LEVELS.has(listed.at(-1)?.id ?? '') ||
    (known[0] ?? 0) > (known.at(-1) ?? 0)
  return [...off, ...(descending ? [...on].reverse() : on)]
}

/**
 * Maps a reasoning select to bars: one per ordinary level, filled up to the current one, with an
 * off level as none filled. Max, Default, Auto, Ultra, prompt-injected and workflow levels keep their names.
 */
export function resolveEffortGlyph(
  descriptor: SelectDescriptor,
  current: string | null,
) {
  const special = new Set([
    ...(descriptor.promptInjectedValues ?? []),
    ...NAMED_LEVELS,
  ])
  const listed = descriptor.options.filter((option) => !special.has(option.id))
  if (listed.length < 2 || listed.length > MAX_BARS || current === null)
    return null
  const levels = fromTheLeast(listed)
  const startsAtOff = OFF_LEVELS.has(levels[0]!.id)
  const count = startsAtOff ? levels.length - 1 : levels.length
  // Off gets no bar, and one bar alone is no scale.
  if (count < 2) return null
  if (special.has(current)) {
    const label =
      descriptor.options.find((option) => option.id === current)?.label ??
      current
    return { count, filled: count, special: label, label }
  }
  const index = levels.findIndex((option) => option.id === current)
  if (index < 0) return null
  return {
    count,
    filled: startsAtOff ? index : index + 1,
    special: null,
    label: levels[index]!.label,
  }
}

/** Bar heights that rise by one whole-pixel step, from about half height up to `maxBar`. */
function effortBarHeights(count: number, maxBar: number): number[] {
  // Rounding each bar separately mixes 1px and 2px steps, so round the step once.
  const step = Math.max(1, Math.round(maxBar / 2 / Math.max(count - 1, 1)))
  return Array.from(
    { length: count },
    (_, index) => maxBar - (count - 1 - index) * step,
  )
}

/**
 * Rising bars on whole pixels so they stay sharp on 1x displays. Color follows the text.
 * The box is centered like the icons beside it; the bars sit on the text baseline inside it.
 */
export function EffortGlyph(props: {
  count: number
  filled: number
  size?: ComposerControlSize
}) {
  const height = props.size === 'xs' ? GLYPH_HEIGHT_XS : GLYPH_HEIGHT_SM
  const step = 4
  const width = step * props.count - 2
  const maxBar = height - BASELINE_INSET
  return (
    <svg
      aria-hidden="true"
      width={width}
      height={height}
      viewBox={`0 0 ${width} ${height}`}
      // Inline size: the composer control CSS forces unsized SVGs to 16px.
      style={
        {
          '--glyph-w': `${width}px`,
          '--glyph-h': `${height}px`,
        } as CSSProperties
      }
      className="h-(--glyph-h)! w-(--glyph-w)! shrink-0 text-current"
      data-composer-effort-glyph
      // Opts out of the control's negative icon margins, so the row's gaps stay true.
      data-composer-control-icon
    >
      {effortBarHeights(props.count, maxBar).map((barHeight, index) => {
        const x = index * step
        return (
          <rect
            key={x}
            x={x}
            y={maxBar - barHeight}
            width={2}
            height={barHeight}
            fill="currentColor"
            opacity={index < props.filled ? 1 : 0.4}
          />
        )
      })}
    </svg>
  )
}

const WITHOUT_BARS = new Set(['default', 'auto', DEFAULT_VARIANT_CHOICE_ID])

/**
 * Bars for a list of the levels: as many as there are levels, filled up to each
 * one. None for a level that leaves it to the model.
 */
export function levelBars(descriptor: SelectDescriptor) {
  const listed = descriptor.options.filter(({ id }) => !WITHOUT_BARS.has(id))
  const levels = fromTheLeast(listed)
  const startsAtOff = OFF_LEVELS.has(levels[0]?.id ?? '')
  const count = levels.length - Number(startsAtOff)
  return new Map(
    levels.map(({ id }, index) => [
      id,
      { count, filled: index + Number(!startsAtOff) },
    ]),
  )
}

/** In 16px: up to five bars of two pixels, or up to eight of one. */
const WIDE_BARS = 5
const MAX_LEVEL_BARS = 8

export function LevelBars({
  count,
  filled,
}: {
  count: number
  filled: number
}) {
  if (count < 2 || count > MAX_LEVEL_BARS) return null
  const width = count > WIDE_BARS ? 1 : 2
  const heights = effortBarHeights(count, 12)
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      className="size-4 fill-current"
      data-level-bars={`${filled}/${count}`}
    >
      {heights.map((height, index) => {
        const x = index * (width + 1) + 1
        return (
          <rect
            key={x}
            x={x}
            y={14 - height}
            width={width}
            height={height}
            opacity={index < filled ? 1 : 0.3}
          />
        )
      })}
    </svg>
  )
}

/** One bolt for Fast. Ultrafast adds an outlined echo behind it, cut away by the surface color. */
export function FastBolt(props: { ultra: boolean }) {
  if (!props.ultra) {
    return (
      <ZapIcon
        aria-hidden="true"
        data-composer-control-icon
        className="size-3 fill-current"
      />
    )
  }
  return (
    <span aria-hidden="true" className="relative h-3 w-3.75 shrink-0">
      <ZapIcon className="absolute top-0 left-0.75 size-3" />
      <ZapIcon
        strokeWidth={4}
        className="absolute top-0 left-0 size-3 fill-current stroke-(--chat-composer-glass-surface) [paint-order:stroke]"
      />
    </span>
  )
}
