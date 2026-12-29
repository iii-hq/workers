import { type KeyboardEvent, useState } from 'react'
import { agentName } from './names'
import { type Chart, type Column, amount, atLeast, OTHER, top, type View } from './usage'

/** The colour of a band: by its place, so an agent keeps it in the legend. */
const tone = (name: string, names: string[]) => (name === OTHER ? 'other' : String(names.indexOf(name)))

/**
 * One bar per day. The day under the pointer, tapped, or chosen with the arrow
 * keys is read out below it, with each agent's share.
 */
export function DayChart({ chart, view }: { chart: Chart; view: View }) {
  const { names, columns } = chart
  const [picked, setPicked] = useState<string | null>(null)
  const max = top(Math.max(...columns.map((column) => column.total)))
  const at = columns.findIndex((column) => column.day === picked)
  const day = columns[at]
  const last = columns.length - 1
  const label = view === 'cost' ? 'Cost' : view === 'tokens' ? 'Tokens' : 'Calls'
  const called = (name: string) => (name === OTHER ? 'Other' : agentName(name, names))
  const total = (column: Column) => (column.bands ? atLeast(column.total, view, column.complete) : 'Not counted')
  const said = (column: Column) => {
    const shares = view === 'calls' ? [] : (column.bands ?? []).filter((band) => band.value > 0)
    return [
      `${column.day}: ${total(column)}`,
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
      <div className="usage-ui-top" aria-hidden>
        {amount(max, view)}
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
        aria-label={`${label} per day, up to ${amount(max, view)}`}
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
        <span>{columns[columns.length - 1]?.day}</span>
      </div>
      <figcaption className="usage-ui-readout">
        {day ? (
          <>
            <span>{day.day}</span>
            <strong>{total(day)}</strong>
          </>
        ) : (
          <span>{label} per day</span>
        )}
        {view === 'calls'
          ? null
          : names.map((name) => {
              const value = day?.bands?.find((band) => band.name === name)?.value
              return (
                <span key={name} className="usage-ui-key">
                  <i data-tone={tone(name, names)} aria-hidden />
                  {called(name)}
                  {value ? ` ${amount(value, view)}` : null}
                </span>
              )
            })}
      </figcaption>
    </figure>
  )
}
