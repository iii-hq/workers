import { type KeyboardEvent, useState } from 'react'
import { agentName } from './names'
import { type Chart, type Column, amount, atLeast, OTHER, top, type View } from './usage'

/** The colour of a band: by its place, so an agent keeps it in the legend. */
export const tone = (name: string, names: string[]) => (name === OTHER ? 'other' : String(names.indexOf(name)))

/**
 * One bar per day or week. The one under the pointer, tapped, or chosen with the arrow
 * keys is read out below it, with each agent's share.
 */
export function DayChart({
  chart,
  view,
  hidden,
  onToggle,
}: {
  chart: Chart
  view: View
  /** The names that are left out. */
  hidden?: ReadonlySet<string>
  /** With it there is a legend, and a click on a name leaves it out or takes it in again. */
  onToggle?: (name: string) => void
}) {
  const { names, columns } = chart
  const [picked, setPicked] = useState<string | null>(null)
  const max = top(Math.max(...columns.map((column) => column.total)))
  const at = columns.findIndex((column) => column.day === picked)
  const day = columns[at]
  const last = columns.length - 1
  const label = view === 'cost' ? 'Cost' : view === 'tokens' ? 'Tokens' : 'Calls'
  const called = (name: string) => (name === OTHER ? 'Other' : agentName(name, names))
  const each = columns[0]?.to ? 'week' : 'day'
  const when = (column: Column) => (column.to ? `${column.day} to ${column.to}` : column.day)
  const total = (column: Column) => (column.bands ? atLeast(column.total, view, column.complete) : 'Not counted')
  const said = (column: Column) => {
    const shares = view === 'calls' ? [] : (column.bands ?? []).filter((band) => band.value > 0)
    return [
      `${when(column)}: ${total(column)}`,
      ...shares.map((band) => `${called(band.name)} ${amount(band.value, view)}`),
    ].join(', ')
  }
  const onKeyDown = (event: KeyboardEvent) => {
    const from = at < 0 ? last + 1 : at
    const steps: Record<string, number> = { ArrowLeft: from - 1, ArrowRight: at + 1, Home: 0, End: last }
    const to = steps[event.key]
    if (to === undefined) return
    event.preventDefault()
    setPicked(columns[Math.min(last, Math.max(0, to))]?.day ?? null)
  }
  return (
    <figure className="usage-ui-chart">
      <div className="usage-ui-scale" aria-hidden>
        {[max, max / 2, 0].map((value) => (
          <span key={value}>{value === 0 ? '0' : amount(value, view)}</span>
        ))}
      </div>
      <div
        className="usage-ui-plot"
        role="slider"
        tabIndex={0}
        aria-valuemin={0}
        aria-valuemax={last}
        aria-valuenow={at < 0 ? last : at}
        aria-valuetext={said(day ?? columns[last])}
        onKeyDown={onKeyDown}
        aria-label={`${label} per ${each}, up to ${amount(max, view)}`}
        onPointerLeave={(event) => {
          if (event.pointerType === 'mouse') setPicked(null)
        }}
      >
        {columns.map((column) => (
          <div
            key={column.day}
            className="usage-ui-day"
            data-picked={column.day === picked ? '' : undefined}
            data-missing={column.bands ? undefined : ''}
            data-at-least={column.bands && !column.complete ? '' : undefined}
            onPointerEnter={() => setPicked(column.day)}
            onPointerDown={() => setPicked(column.day)}
          >
            {column.bands?.map((band) =>
              band.value > 0 ? (
                <i
                  key={band.name}
                  data-tone={tone(band.name, names)}
                  style={{ height: `${(band.value / max) * 100}%` }}
                />
              ) : null,
            )}
          </div>
        ))}
      </div>
      <div className="usage-ui-ends" aria-hidden>
        <span>{columns[0]?.day}</span>
        <span>{columns[last]?.to ?? columns[last]?.day}</span>
      </div>
      <figcaption className="usage-ui-readout">
        {day ? (
          <>
            <span>{when(day)}</span>
            <strong>{total(day)}</strong>
          </>
        ) : (
          <span>
            {label} per {each}
          </span>
        )}
        {onToggle
          ? names.map((name) => {
              const value = day?.bands?.find((band) => band.name === name)?.value
              return (
                <button
                  key={name}
                  type="button"
                  className="usage-ui-key"
                  aria-pressed={!hidden?.has(name)}
                  title={hidden?.has(name) ? 'Take it in again' : 'Leave it out'}
                  onClick={() => onToggle(name)}
                >
                  <i data-tone={tone(name, names)} aria-hidden />
                  {called(name)}
                  {value ? ` ${amount(value, view)}` : null}
                </button>
              )
            })
          : null}
      </figcaption>
    </figure>
  )
}
