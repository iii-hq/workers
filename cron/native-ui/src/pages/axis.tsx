/**
 * Every schedule on one time axis (C6), on a wide window: a lane each, the
 * load under the same hours, and the schedule picked in a column beside.
 */

import {
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  Row,
  Scroll,
  Show,
  StatusDot,
  Text,
  Timeline,
  untrack,
} from '@iii-dev/native-ui'
import type { Schedule } from '../model/api'
import { nextOf } from '../model/fires'
import { tracks, type Zoom, zoomWindow } from '../model/tracks'
import { isDense } from '../model/words'
import { clock, hues, listing, now, schedule, useWindow } from '../store'
import { Waiting } from '../ui'
import { Beside } from './schedule'

const LABELS = 220
/** Kept while the app runs: coming back from a page shows the same thing. */
const [zoom, setZoom] = createSignal<Zoom>(1)
const [picked, setPicked] = createSignal<{ id: string; run: string | null } | null>(null)

export { setZoom, zoom }

export function Axis(props: { matches: (s: Schedule) => boolean; searching: boolean }) {
  const range = () => (listing() ? zoomWindow(zoom(), clock(), now()) : null)
  const { window, error } = useWindow(range, 100)
  // The zoom of the window on screen: the last one stays until the next one's is read.
  const drawn = createMemo((last: Zoom) => {
    const w = window()
    const r = untrack(range)
    return w && w.from === r?.from && w.to === r.to ? untrack(zoom) : last
  }, untrack(zoom))
  const view = createMemo(() => {
    const l = listing()
    const w = window()
    return l && w ? tracks(l, w, hues(), drawn(), now(), props.matches) : null
  })
  /** The one picked; before that, the one that runs next. */
  const shown = createMemo(() => {
    const chosen = schedule(picked()?.id)
    if (chosen) return chosen
    let first: Schedule | undefined
    let soonest = Number.POSITIVE_INFINITY
    for (const s of listing()?.schedules ?? []) {
      const at = isDense(s) ? null : nextOf(s, undefined, now())
      if (at !== null && at < soonest) {
        soonest = at
        first = s
      }
    }
    return first ?? listing()?.schedules[0]
  })

  // The one picked may be gone: what is shown then is not what was opened.
  const isPicked = () => picked() !== null && picked()?.id === shown()?.id
  const run = () => (isPicked() ? (picked()?.run ?? null) : null)

  return (
    <Show
      when={view()}
      fallback={
        <Show when={error()} fallback={<Waiting what="the schedules" />}>
          <EmptyState testTag="error" icon="clock" title="Couldn’t read when they run" description={error()} />
        </Show>
      }
    >
      <Row weight={1} align="stretch" testTag="axis">
        <Show
          when={view()?.tracks.length}
          fallback={
            <Column weight={1} justify="center">
              <EmptyState
                testTag="empty"
                icon={props.searching ? 'search' : 'clock'}
                title={props.searching ? 'No schedule matches' : 'Nothing is scheduled'}
                description={
                  props.searching
                    ? 'It looks in their names, what they call and whose they are.'
                    : 'The ones you make are here, with the ones workers set in their code and the ones chats ask for.'
                }
              />
            </Column>
          }
        >
          <Column weight={1}>
            <Timeline
              testTag="tracks"
              weight={1}
              now
              from={view()?.from}
              to={view()?.to}
              zone={clock().timezone}
              tracks={view()?.tracks ?? []}
              highlights={view()?.highlights ?? []}
              labelWidth={LABELS}
              selected={shown()?.id}
              onSelect={(id: string, run: string | null) => setPicked({ id, run })}
            />
            <Divider />
            <Row align="center">
              <Column width={LABELS} gap={2} padding={[10, 12]}>
                <Text role="strong" maxLines={1}>
                  {view()?.load.title ?? ''}
                </Text>
                <Text role="small" tone="muted" maxLines={2} visible={!!view()?.load.without}>
                  {view()?.load.without ?? ''}
                </Text>
              </Column>
              <Chart
                testTag="load"
                weight={1}
                kind="bar"
                height={44}
                series={view()?.load.counts ?? []}
                tones={view()?.load.tones ?? []}
                labels={view()?.load.labels ?? []}
                min={0}
              />
            </Row>
            <Row gap={8} padding={[4, 16, 14, LABELS]} visible={!!view()?.together} testTag="together">
              <StatusDot tone="warn" />
              <Text role="small" tone="warning" weight={1}>
                {view()?.together ?? ''}
              </Text>
            </Row>
          </Column>
        </Show>
        <Show when={shown()}>
          <Divider vertical />
          <Scroll width={320}>
            <Beside schedule={shown() as Schedule} run={run()} opened={isPicked()} />
          </Scroll>
        </Show>
      </Row>
    </Show>
  )
}
