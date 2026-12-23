/** The History drawing: a lane per project or agent, bars by state, markers for events and commands, a playhead and a scrubber. */

import { Button } from '@iii-dev/console-ui'
import { ArrowUp, X } from '@iii-workers/icons'
import { barsAt, density, type Marker, type Timeline, ticks, xOf } from './charts'
import { OriginIcon } from './drawings'
import { TILE_GLYPH } from './glyphs'
import { originWord } from './board-data'
import { outcomeOf, stateWord } from './model'
import type { ActivitySummary } from './types'
import { useWidth } from './media'

const hhmm = (t: number) => new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })
const BINS = 48

/** Under this width a lane's label sits above its track, and the workers fold into one line. */
const NARROW = 520
const pct = (x: number) => `${(x * 100).toFixed(3)}%`

function markerLabel(m: Marker): string {
  if (m.command) return `${m.word} by ${originWord(m.command.origin)}, ${hhmm(m.at)}`
  return `${m.word}, ${m.until ? `from ${hhmm(m.at)} to ${hhmm(m.until)}` : hhmm(m.at)}`
}

export function TimelineChart({ timeline, at, onAt, selected, onSelect, onOpen, label }: { timeline: Timeline; at: number; onAt: (x: number) => void; selected: string | null; onSelect: (id: string | null) => void; onOpen: (id: string) => void; label: string }) {
  const { from, to } = timeline
  const playhead = from + at * (to - from)
  const under = barsAt(timeline, playhead)
  const all = timeline.lanes.flatMap((l) => l.rows.flatMap((r) => r.markers.map((m) => m.at)))
  const bins = density(all, from, to, BINS)
  const peak = Math.max(1, ...bins)
  const { ref, width } = useWidth()
  const narrow = width > 0 && width < NARROW
  return (
    <div className="cp-ui-tl-wrap" ref={ref}>
      <div className={`cp-ui-tl${narrow ? ' is-narrow' : ''}`} role="group" aria-label={label}>
        <div className="cp-ui-tl-axis">
          <span />
          <span className="cp-ui-tl-ticks" aria-hidden="true">
            {ticks(from, to).map((t, i, list) => (
              <span key={t}>{i === list.length - 1 ? 'now' : hhmm(t)}</span>
            ))}
          </span>
        </div>
        {timeline.lanes.map((lane) => (
          <div key={lane.key} className="cp-ui-tl-lane">
            <span className="cp-ui-tl-ll" title={lane.label}>
              {lane.label}
              <span className="cp-ui-faint">{lane.count}</span>
            </span>
            {narrow && lane.key === '_infra' ? (
              <span className="cp-ui-meta cp-ui-tl-sum">{`${lane.count} ${lane.count === 1 ? 'worker' : 'workers'} on this machine`}</span>
            ) : (
            <div className="cp-ui-tl-track">
              {lane.rows.map((row, i) => (
                <div key={i} className="cp-ui-tl-row">
                  {row.bars.map((b) => (
                    <button
                      key={b.id}
                      type="button"
                      className={`cp-ui-tl-bar cp-ui-t-${b.tone}${b.live ? ' is-live' : ''}${at < 0.999 && under.includes(b) ? ' is-at' : ''}`}
                      style={{ left: pct(xOf(b.from, from, to)), width: pct(Math.max(0, xOf(b.to, from, to) - xOf(b.from, from, to))) }}
                      title={`${b.name} · ${stateWord(b.state)}`}
                      aria-label={`${b.name}, ${stateWord(b.state)}, from ${hhmm(b.from)}${b.live ? ' until now' : ` to ${hhmm(b.to)}`}`}
                      onClick={() => onOpen(b.activity_id)}
                    >
                      <span className="cp-ui-trunc">{b.name}</span>
                    </button>
                  ))}
                  {row.markers.map((m) =>
                    m.until ? <span key={`${m.id}-until`} className="cp-ui-tl-until" aria-hidden="true" style={{ left: pct(xOf(m.at, from, to)), width: pct(xOf(m.until, from, to) - xOf(m.at, from, to)) }} /> : null,
                  )}
                  {row.markers.map((m) => (
                    <button
                      key={m.id}
                      type="button"
                      className={`cp-ui-mk is-${m.shape} is-${m.tone}${selected === m.id ? ' is-on' : ''}`}
                      style={{ left: pct(xOf(m.at, from, to)) }}
                      aria-label={markerLabel(m)}
                      aria-pressed={selected === m.id}
                      title={markerLabel(m)}
                      onClick={() => onSelect(selected === m.id ? null : m.id)}
                    >
                      {m.origin ? <OriginIcon origin={m.origin} /> : m.sent ? <ArrowUp size={TILE_GLYPH} aria-hidden="true" /> : null}
                    </button>
                  ))}
                </div>
              ))}
            </div>
            )}
          </div>
        ))}
        <span className="cp-ui-tl-now" aria-hidden="true" />
        <span className="cp-ui-tl-ph" style={{ ['--at' as string]: String(at) }} aria-hidden="true" />
      </div>
      <div className="cp-ui-scrub">
        <span className="cp-ui-scrub-d" aria-hidden="true">
          {bins.map((n, i) => (
            <i key={i} style={{ height: `${n === 0 ? 0 : 20 + (n / peak) * 80}%` }} />
          ))}
        </span>
        <input type="range" min={0} max={1000} value={Math.round(at * 1000)} aria-label="Scrub through history" aria-valuetext={`${hhmm(playhead)}, ${under.length} ${under.length === 1 ? 'activity' : 'activities'}`} onChange={(e) => onAt(Number(e.target.value) / 1000)} />
      </div>
      <div className="cp-ui-tl-key">
        <span className="cp-ui-meta">
          {at >= 0.999 ? 'Now' : hhmm(playhead)} · {under.length} {under.length === 1 ? 'activity' : 'activities'}
        </span>
        <span className="cp-ui-lg">
          <i className="cp-ui-mk is-diamond is-wait" aria-hidden="true" /> Asked you
        </span>
        <span className="cp-ui-lg">
          <i className="cp-ui-mk is-diamond is-fail" aria-hidden="true" /> Failed
        </span>
        <span className="cp-ui-lg">
          <i className="cp-ui-mk is-diamond is-warn" aria-hidden="true" /> Needs a look
        </span>
        <span className="cp-ui-lg">
          <i className="cp-ui-mk is-round is-ink" aria-hidden="true" /> Command
        </span>
        <span className="cp-ui-lg">
          <i className="cp-ui-mk is-round is-ink" aria-hidden="true">
            <ArrowUp size={TILE_GLYPH} />
          </i>
          Sent without asking
        </span>
      </div>
    </div>
  )
}

/** The card a selected marker opens: the command, who asked, what it did. */
export function MarkerCard({ marker, activity, onClose, onOpen }: { marker: Marker; activity: ActivitySummary | null; onClose: () => void; onOpen: (id: string) => void }) {
  const c = marker.command
  const outcome = c ? outcomeOf({ status: c.status }) : null
  return (
    <div className="cp-ui-mcard" role="region" aria-label={marker.word}>
      <div className="cp-ui-hrow">
        {c ? <OriginIcon origin={c.origin} size={16} /> : null}
        <b>{marker.word}</b>
        <span className="cp-ui-meta cp-ui-trunc">
          {[activity?.label, c ? `by ${originWord(c.origin)}` : null].filter(Boolean).join(' · ')}
        </span>
        <Button className="cp-ui-sp" size="sm" variant="ghost" aria-label="Close" onClick={onClose}>
          <X size={16} />
        </Button>
      </div>
      {c?.detail && <p className="cp-ui-desc">{c.detail}</p>}
      {c?.counts && (
        <div className="cp-ui-hrow">
          <span className="cp-ui-token">
            <b>{c.counts.stopped}</b> {c.action === 'stop' ? 'stopped' : 'changed'}
          </span>
          <span className="cp-ui-token">
            <b>{c.counts.kept}</b> kept
          </span>
          <span className="cp-ui-token">
            <b>{c.counts.skipped}</b> skipped
          </span>
        </div>
      )}
      <div className="cp-ui-hrow">
        <span className={`cp-ui-ev-dot cp-ui-t-${outcome === 'completed' ? 'done' : outcome === 'partial' || outcome === 'awaiting_approval' ? 'wait' : outcome === 'failed' ? 'fail' : 'run'}`} aria-hidden="true" />
        <span>{outcome == null ? stateWord(activity?.observed_state ?? 'unknown') : outcome === 'completed' ? 'Done' : outcome === 'partial' ? 'Partly done' : outcome === 'failed' ? 'Failed' : outcome === 'awaiting_approval' ? 'Waiting for approval' : 'Working'}</span>
        <span className="cp-ui-meta">{hhmm(marker.at)}</span>
        {marker.activity_id && (
          <Button className="cp-ui-sp" size="sm" variant="secondary" onClick={() => onOpen(marker.activity_id as string)}>
            Open
          </Button>
        )}
      </div>
    </div>
  )
}

