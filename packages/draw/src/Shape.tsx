import { memo, useMemo } from 'react'
import { linePoints, type Mark, markBox, markKind, type Size } from './marks'
import { strokePath } from './stroke'
import { TEXT_FAMILY, TEXT_RIM, TEXT_WEIGHT, textBlock } from './text'

const UNSET_COLOR = 'var(--color-accent)'

/** What a mark draws, in the view's pixels. A pin is its number alone. */
export const Shape = memo(function Shape({ mark, width, height }: { mark: Mark } & Size) {
  const kind = markKind(mark)
  const path = useMemo(
    () => (kind === 'draw' ? strokePath(linePoints(mark, { width, height })) : ''),
    [kind, mark, width, height],
  )
  if (kind === 'pin') return null
  const color = mark.color ?? UNSET_COLOR
  // Without a width of its own a line is as wide on every screen (styles.css).
  const line = { stroke: color, strokeWidth: mark.lineWidth }
  if (kind === 'draw') return <path d={path} {...line} />
  if (kind === 'text') return <TextLines mark={mark} width={width} height={height} />
  if (kind === 'rect') {
    const box = markBox(mark)
    return (
      <rect
        x={box.left * width}
        y={box.top * height}
        width={(box.right - box.left) * width}
        height={(box.bottom - box.top) * height}
        {...line}
      />
    )
  }
  const head = `arrow-${mark.id}`
  return (
    <>
      <defs>
        <marker id={head} viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5" markerHeight="5" orient="auto">
          <path d="M0 0 L10 5 L0 10 z" fill={color} stroke="none" />
        </marker>
      </defs>
      <line
        x1={mark.x * width}
        y1={mark.y * height}
        x2={(mark.x2 ?? mark.x) * width}
        y2={(mark.y2 ?? mark.y) * height}
        {...line}
        markerEnd={`url(#${head})`}
      />
    </>
  )
})

function TextLines({ mark, width, height }: { mark: Mark } & Size) {
  const { left, size, lines } = textBlock(mark, { width, height })
  return (
    <text
      className="iii-draw-words"
      fill={mark.color ?? UNSET_COLOR}
      strokeWidth={size * TEXT_RIM}
      fontFamily={TEXT_FAMILY}
      fontWeight={TEXT_WEIGHT}
      fontSize={size}
    >
      {lines.map(({ words, baseline }) => (
        <tspan key={baseline} x={left} y={baseline}>
          {words}
        </tspan>
      ))}
    </text>
  )
}
