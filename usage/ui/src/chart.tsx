import { useState } from 'react'
import { agentName } from './names'
import { type Chart, amount, atLeast, OTHER, top, type View } from './usage'

/** The colour of a band: by its place, so an agent keeps it in the legend. */
const tone = (name: string, names: string[]) => (name === OTHER ? 'other' : String(names.indexOf(name)))

/**
 * One bar per day. The day under the pointer, or tapped, is read out below
 * it; the same numbers are in the table by day, which is what a screen reader
 * is pointed to.
 */
export function DayChart({ chart, view }: { chart: Chart; view: View }) {
  const { names, columns } = chart
  const [picked, setPicked] = useState<string | null>(null)
  const max = top(Math.max(...columns.map((column) => column.total)))
  const day = columns.find((column) => column.day === picked)
  const label = view === 'cost' ? 'Cost' : view === 'tokens' ? 'Tokens' : 'Calls'
  return (
    <figure className="usage-ui-chart">
      <div className="usage-ui-top" aria-hidden>
        {amount(max, view)}
      </div>
      <div
        className="usage-ui-plot"
        role="img"
        aria-label={`${label} per day, ${columns[0]?.day} to ${columns[columns.length - 1]?.day}, up to ${amount(max, view)}. The table by day has the numbers.`}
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
            <strong>{day.bands ? atLeast(day.total, view, day.complete) : 'Not counted'}</strong>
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
                  {name === OTHER ? 'Other' : agentName(name, names)}
                  {value ? ` ${amount(value, view)}` : null}
                </span>
              )
            })}
      </figcaption>
    </figure>
  )
}
