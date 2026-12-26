// After T3 Code's `slides.tsx`: see NOTICE.

import { useState } from 'react'
import type { Family } from '../../../../src/report/types'
import { familyColor, Logo } from '../families'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { Label, labelSize, Named, Plural, Slide, Total, WITH_LOGO } from '../parts'
import { d } from '../stage'

export const hovers = () => window.matchMedia('(hover: hover)').matches

export interface FlowNode {
  readonly name: string
  readonly family: Family
  readonly tasks: number
}

export function HandoffsSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const pairs = report.handoffs!
  const [most] = pairs
  const [pointed, setPointed] = useState<string | null>(null)
  // The line leaves while a band is pointed at. Its number counts up only the first time.
  const [counted, setCounted] = useState(false)
  const point = (next: string | null) => {
    setPointed(next)
    setCounted(true)
  }
  const [from, to] = [format.nickname(most!.from.name), format.nickname(most!.to.name)]
  const [giver, taker] = from === to ? [most!.from.name, most!.to.name] : [from, to]

  const takerName = (
    <Named family={most!.to.family} color="inherit" long>
      {taker}
    </Named>
  )

  const nodes = (side: 'from' | 'to'): readonly FlowNode[] => {
    const byName = new Map<string, FlowNode>()
    for (const pair of pairs) {
      const { name, family } = pair[side]
      byName.set(name, { name, family, tasks: (byName.get(name)?.tasks ?? 0) + pair.tasks })
    }
    // The busiest pair goes on top of both sides, so its band runs straight across.
    const first = most![side].name
    return [...byName.values()].sort((a, b) => Number(b.name === first) - Number(a.name === first) || b.tasks - a.tasks)
  }
  // Both sides are drawn 1000 tall. A small model still needs room for its name.
  const place = (list: readonly FlowNode[]) => {
    const total = list.reduce((sum, node) => sum + node.tasks, 0)
    const gap = 26
    const least = vp.portrait ? 62 : 74
    const raw = list.map((node) => Math.max(least, (node.tasks / total) * 1000))
    const scale = (1000 - gap * (list.length - 1)) / raw.reduce((sum, height) => sum + height, 0)
    let y = 0
    return new Map(
      list.map((node, index) => {
        const height = raw[index]! * scale
        const entry = { ...node, y, height, used: 0 }
        y += height + gap
        return [node.name, entry] as const
      }),
    )
  }
  const left = place(nodes('from'))
  const right = place(nodes('to'))
  const ribbons = pairs.map((pair, index) => {
    const a = left.get(pair.from.name)!
    const b = right.get(pair.to.name)!
    const [ah, bh] = [(pair.tasks / a.tasks) * a.height, (pair.tasks / b.tasks) * b.height]
    const [ay, by] = [a.y + a.used, b.y + b.used]
    a.used += ah
    b.used += bh
    return {
      key: `${pair.from.name}>${pair.to.name}`,
      path: `M0,${ay} C500,${ay} 500,${by} 1000,${by} V${by + bh} C500,${by + bh} 500,${ay + ah} 0,${ay + ah} Z`,
      pair,
      main: index === 0,
      color: familyColor(pair.from.family, true),
    }
  })
  const shown = ribbons.find(({ key }) => key === pointed)
  const topLit = shown === undefined || shown.main
  const spoken = (name: string) => (vp.portrait ? format.nickname(name) : name)
  const names = (side: typeof left, align: 'left' | 'right') =>
    [...side.values()].map((node, index) => (
      <div
        key={node.name}
        className="hz-lit"
        style={{
          position: 'absolute',
          pointerEvents: 'none',
          ...(node.height < 110
            ? { top: `${(node.y + node.height / 2) / 10}%`, transform: 'translateY(-50%)' }
            : { top: `calc(${node.y / 10}% + ${vp.portrait ? 7 : 11}px)` }),
          [align]: vp.portrait ? 10 : 18,
          display: 'flex',
          flexDirection: vp.portrait ? 'column' : 'row',
          alignItems: vp.portrait ? (align === 'left' ? 'flex-start' : 'flex-end') : 'baseline',
          gap: vp.portrait ? 0 : 10,
          ...d(520 + index * 60),
        }}
      >
        <Label
          vp={vp}
          strong
          style={{
            ...WITH_LOGO,
            fontSize: vp.portrait ? 13.5 : labelSize(vp) + 5,
            fontWeight: 700,
            letterSpacing: '-0.03em',
            ...(index === 0 && topLit ? { color: '#14161D' } : {}),
            transition: 'color 180ms ease',
          }}
        >
          <Logo family={node.family} style={{ alignSelf: 'center' }} />
          {node.name}
        </Label>
        {vp.portrait ? null : (
          <Label vp={vp} style={index === 0 && topLit ? { color: 'rgba(20,22,29,.72)' } : undefined}>
            {format.count(node.tasks, locale)}
          </Label>
        )}
      </div>
    ))
  return (
    <Slide
      vp={vp}
      title={
        <>
          {takerName} works for{' '}
          <Named family={most!.from.family} dark long>
            {giver}
          </Named>
          .
        </>
      }
      line={
        shown ? (
          <>
            {spoken(shown.pair.from.name)} gave {spoken(shown.pair.to.name)}{' '}
            <b>{format.count(shown.pair.tasks, locale)}</b>{' '}
            <Plural n={shown.pair.tasks} one="task">
              tasks
            </Plural>
            .
          </>
        ) : (
          <>
            {giver} gave it <b>{counted ? format.count(most!.tasks, locale) : <Total value={most!.tasks} />}</b> tasks.
          </>
        )
      }
    >
      <div
        role="img"
        aria-label={[
          'Tasks each model handed to another',
          ...pairs.map((pair) => `${pair.from.name} → ${pair.to.name}: ${format.count(pair.tasks, locale)}`),
        ].join(', ')}
        style={{
          position: 'relative',
          flex: 1,
          minHeight: 0,
          overflow: 'hidden',
          borderRadius: vp.portrait ? 8 : 12,
        }}
      >
        <svg
          role="img"
          aria-label="Which model handed tasks to which"
          viewBox="0 0 1000 1000"
          preserveAspectRatio="none"
          className="wr-reveal"
          style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', ...d(180) }}
        >
          {ribbons.map((ribbon) => (
            // biome-ignore lint/a11y/noStaticElementInteractions: pointing only shows a detail of a picture that is already explained in words.
            <path
              key={ribbon.key}
              d={ribbon.path}
              fill={ribbon.color}
              fillOpacity={shown ? (shown.key === ribbon.key ? 1 : 0.14) : ribbon.main ? 1 : 0.34}
              style={{ transition: 'fill-opacity 180ms ease', cursor: 'pointer' }}
              onPointerEnter={(event) => {
                if (event.pointerType === 'mouse') point(ribbon.key)
              }}
              onPointerLeave={(event) => {
                if (event.pointerType === 'mouse') point(null)
              }}
              onClick={() => point(pointed === ribbon.key && !hovers() ? null : ribbon.key)}
            />
          ))}
        </svg>
        {names(left, 'left')}
        {names(right, 'right')}
      </div>
    </Slide>
  )
}
