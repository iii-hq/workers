// The Overview's second view (Timeline): every track of the environment on one time axis, and under it each change
// with what it did to the 5xx share (the hour before it against the hour after). Built from reads the worker can make:
// deployments, activity, scale events, config versions, health events, the checks run here and the router's traffic.

import { type Host, Skeleton } from '@iii-dev/console-ui'
import { useMemo, useState } from 'react'
import { useCloud } from './api'
import * as cl from './cloud'
import { useConfigVersions, useEnvHealth, useScaleEvents, useTraffic } from './cloudData'
import { servingOf, useDeployments } from './EnvOverview'
import { dayOf, timeOf } from './loglines'
import { plural } from './model'
import { ReadFailed } from './OverviewPanels'
import type { Route } from './route'
import { changesOf, errorsCompared, type Mark, marksOf, PERIOD_MS, place, TRACKS, trackOf } from './timelineData'
import type { Activity, Status, TrafficPeriod } from './types'

const RANGES: TrafficPeriod[] = ['1h', '24h', '7d']
const WORDS: Record<TrafficPeriod, string> = { '1h': 'hour', '24h': '24 hours', '7d': '7 days' }

/** The axis labels: five evenly spaced times, with the day when the period is longer than one. */
export function ticksOf(from: number, to: number, period: TrafficPeriod): { at: number; label: string }[] {
  return [0, 1, 2, 3, 4].map((i) => {
    const at = from + ((to - from) * i) / 4
    const iso = new Date(at).toISOString()
    return { at, label: period === '7d' ? dayOf(iso) : timeOf(iso).slice(0, 5) }
  })
}

const when = (at: number) => {
  const iso = new Date(at).toISOString()
  return `${dayOf(iso)} ${timeOf(iso)}`
}

export function Timeline({
  host,
  status,
  envId,
  go,
}: {
  host: Host
  status: Status
  envId: string
  go: (r: Route) => void
}) {
  const [period, setPeriod] = useState<TrafficPeriod>('24h')
  const feed = useDeployments(host, status, envId)
  const team = status.project?.team?.id
  const cp = status.project?.cloud_project?.id
  const activity = useCloud<Activity>(
    host,
    status,
    null,
    team && cp ? `/teams/${team}/projects/${cp}/activity?environment=${envId}` : null,
  )
  const scale = useScaleEvents(host, status, envId)
  const versions = useConfigVersions(host, status, envId)
  const health = useEnvHealth(host, status, envId)
  const traffic = useTraffic(host, status, envId, period)

  // The window is made when the page reads again, so "last 24 hours" moves on with each read, never by itself.
  const now = useMemo(() => Date.now(), [status.refreshed_at, period])
  const from = now - PERIOD_MS[period]
  const marks = useMemo(
    () =>
      marksOf(
        {
          deployments: feed.data?.deployments,
          checks: status.checks?.filter((c) => c.environment_id === envId),
          activity: activity.data?.entries,
          versions: versions.data?.versions,
          scale: scale.data?.events,
          health: health.data,
        },
        from,
        now,
      ),
    [feed.data, status.checks, envId, activity.data, versions.data, scale.data, health.data, from, now],
  )
  const reads = [
    ['deployments', feed],
    ['activity', activity],
    ['scale events', scale],
    ['config versions', versions],
    ['health', health],
  ] as const
  const failed = reads.filter(([, r]) => r.error && !r.data).map(([name]) => name)
  const loading = reads.every(([, r]) => r.loading && !r.data)
  const serving = servingOf(status, envId, feed.data?.deployments)
  const list = changesOf(marks)
  const env = status.project?.environments.find((e) => e.id === envId)?.name ?? 'this environment'

  return (
    <div className="tl">
      <cl.Panel
        title="Timeline"
        count={marks.length}
        end={<cl.RangeToggle<TrafficPeriod> ranges={RANGES} value={period} onChange={setPeriod} />}
        aria-label="Timeline"
        role="region"
      >
        {loading ? (
          <div className="tl-tracks" aria-busy="true">
            {TRACKS.map((t) => (
              <div key={t.id} className="tl-track">
                <Skeleton className="tl-skel-label" />
                <Skeleton className="tl-skel-lane" />
              </div>
            ))}
          </div>
        ) : (
          <>
            <div className="tl-tracks">
              {TRACKS.map((t) => {
                const on = trackOf(marks, t.id)
                return (
                  <div key={t.id} className="tl-track">
                    <span className="tl-label" title={t.label}>
                      {t.label}
                    </span>
                    <span
                      className="tl-lane"
                      role="img"
                      aria-label={`${t.label}: ${on.length ? plural(on.length, 'event') : 'nothing'} in the last ${WORDS[period]}`}
                    >
                      {on.map((m) => (
                        <span
                          key={m.id}
                          className="tl-mark"
                          data-tone={m.tone}
                          title={`${m.stamp} · ${m.what} · ${when(m.at)}`}
                          style={{ left: `${place(m.at, from, now)}%` }}
                        />
                      ))}
                    </span>
                  </div>
                )
              })}
              <div className="tl-track tl-axis" aria-hidden>
                <span className="tl-label" />
                <span className="tl-ticks">
                  {ticksOf(from, now, period).map((t, i) => (
                    <span key={t.at} data-edge={i === 0 ? 'start' : i === 4 ? 'end' : undefined}>
                      {t.label}
                    </span>
                  ))}
                </span>
              </div>
            </div>
            {serving ? <p className="tl-note">{`Live now: #${serving.number}. Times are in your time zone.`}</p> : null}
            {failed.length ? (
              <ReadFailed
                what={failed.join(', ')}
                note={`${failed.length === 1 ? 'Its track is' : 'Their tracks are'} left out.`}
                retry={() => {
                  for (const [, r] of reads) r.refetch()
                }}
              />
            ) : null}
          </>
        )}
      </cl.Panel>
      <cl.Panel
        flush
        title="Changes"
        count={list.length}
        end={<span className="tl-faint">5xx: the hour before → the hour after</span>}
        aria-label="Changes"
        role="region"
      >
        {list.length ? (
          <ul className="tl-changes">
            {list.map((m) => (
              <ChangeRow
                key={m.id}
                m={m}
                compared={m.measured ? errorsCompared(traffic.data, m.at) : null}
                onOpen={
                  m.deployment ? () => go({ at: 'env', env: envId, deploy: m.deployment, view: 'timeline' }) : undefined
                }
              />
            ))}
          </ul>
        ) : (
          <div className="lg-empty">
            <h3>{loading ? 'Reading the timeline' : `Nothing happened on ${env}`}</h3>
            <p>
              {loading
                ? 'Deployments, checks, config, scaling and health events come in here.'
                : `No deployment, check, config change, scaling or restart in the last ${WORDS[period]}. Pick a longer range to look further back.`}
            </p>
          </div>
        )}
      </cl.Panel>
    </div>
  )
}

function ChangeRow({
  m,
  compared,
  onOpen,
}: {
  m: Mark
  compared: ReturnType<typeof errorsCompared> | null
  onOpen?: () => void
}) {
  return (
    <li className="tl-change">
      <cl.Stamp tone={m.tone}>{m.stamp}</cl.Stamp>
      <span className="tl-what">
        {onOpen ? (
          <button type="button" className="iii-cloud-linkbtn tl-open" onClick={onOpen}>
            {m.what}
          </button>
        ) : (
          m.what
        )}
        <span className="tl-faint">
          {m.by ? `${m.by} · ` : ''}
          <span className="iii-cloud-mono">{when(m.at)}</span>
        </span>
      </span>
      <span className="tl-did" data-tone={compared?.tone} title={compared?.title}>
        {compared
          ? compared.text === '—'
            ? compared.text
            : compared.text === '='
              ? '5xx unchanged'
              : `5xx ${compared.text}`
          : ''}
      </span>
    </li>
  )
}
