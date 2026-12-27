/**
 * Timeline draws lanes of marks over an axis of time: past marks solid, the
 * ones to come hollow, a line for now that moves by itself. A schedule too
 * frequent to draw is a `band`, with only its failures as marks.
 *
 * The worker works out a day's start in the person's zone (iii.env.timeZone);
 * this example keeps to UTC.
 */
import { Column, createSignal, defineApp, Page, Scroll, Text, Timeline } from '@iii-dev/native-ui'

const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR

function Root() {
  const now = Date.now()
  const day = now - (now % DAY)
  const [picked, setPicked] = createSignal('none')
  const at = (h: number) => day + h * HOUR
  return (
    <Page title="Timeline">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Timeline
            from={day}
            to={day + DAY}
            now
            zone="UTC"
            onSelect={(track, mark) => setPicked(`${track} ${mark ?? ''}`)}
            highlights={[{ at: at(15), for: 20 * MIN, tone: 'warning', label: 'Two start together' }]}
            tracks={[
              {
                id: 'sync',
                label: 'Sync inventory',
                detail: 'every 5 minutes',
                hue: 'blue',
                band: { every: 5 * MIN },
                marks: [{ id: 'failed', at: at(3.2), for: 12_000, state: 'failed' }],
              },
              {
                id: 'sessions',
                label: 'Clean old sessions',
                detail: 'every 3 hours',
                hue: 'purple',
                marks: [0, 3, 6, 9, 12, 15, 18, 21].map((h) => ({ id: `s${h}`, at: at(h), for: 95_000 })),
              },
              {
                id: 'backup',
                label: 'Back up Postgres',
                detail: 'at 15:00',
                hue: 'green',
                marks: [{ at: at(15), for: 21 * MIN }],
              },
              { id: 'payouts', label: 'Reconcile payouts', hue: 'rose', marks: [], note: 'Next on the 1st' },
            ]}
          />
          <Text role="small" tone="muted">{`Picked: ${picked()}`}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
