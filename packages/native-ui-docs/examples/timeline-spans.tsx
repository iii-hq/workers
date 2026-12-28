/**
 * A Timeline's track can have `spans`: work with what is done of it, the day
 * it is due and the day it will land. Spans that overlap go on lines of their
 * own. With `items` a span is a block for each ticket. A tap is
 * `onSelect(track, span, item)`, with null for what it wasn't on.
 */
import { Column, createSignal, defineApp, Page, type Part, Scroll, Text, Timeline } from '@iii-dev/native-ui'

const DAY = 86_400_000
const parts = (done: number, review: number, doing: number, todo: number): Part[] => [
  { state: 'done', value: done },
  { state: 'review', value: review },
  { state: 'doing', value: doing },
  { state: 'todo', value: todo },
]

function Root() {
  const today = Math.floor(Date.now() / DAY) * DAY + DAY / 2
  const day = (n: number) => today + n * DAY
  const [picked, setPicked] = createSignal<(string | null)[]>([])
  return (
    <Page title="All projects">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Timeline
            from={day(-30)}
            to={day(40)}
            zone="UTC"
            now
            nowLabel="Today"
            months
            selected={picked()[0]}
            onSelect={(track, span, item) => setPicked([track, span ?? null, item ?? null])}
            tracks={[
              {
                id: 'webhooks',
                label: 'Webhooks v2',
                hue: 'blue',
                end: '55%',
                parts: parts(24, 3, 4, 13),
                detail: '4 days late',
                detailTone: 'attention',
                detailIcon: 'triangle-alert',
                asks: 3,
                spans: [
                  {
                    id: 'retry',
                    from: day(-28),
                    to: day(-14),
                    due: day(-14),
                    parts: parts(1, 0, 0, 0),
                    label: 'Retry policy',
                  },
                  {
                    id: 'signed',
                    from: day(-13),
                    to: day(5),
                    due: day(5),
                    lands: day(12),
                    parts: parts(7, 1, 3, 1),
                    label: 'Signed payloads',
                    detail: '7/12',
                    who: [
                      { name: 'Backend Engineer', icon: 'bot', hue: 'blue' },
                      { name: 'QA Engineer', icon: 'bot', hue: 'purple' },
                    ],
                  },
                  {
                    id: 'audit',
                    from: day(-6),
                    to: day(17),
                    due: day(17),
                    lands: day(15),
                    parts: parts(3, 1, 1, 4),
                    label: 'Security audit',
                    detail: '3/9',
                  },
                ],
              },
              {
                id: 'mobile',
                label: 'Mobile onboarding',
                hue: 'teal',
                end: '81%',
                parts: parts(35, 2, 2, 4),
                detail: '1 day early',
                detailTone: 'success',
                detailIcon: 'circle-check',
                spans: [
                  {
                    id: 'details',
                    from: day(-20),
                    to: day(8),
                    due: day(8),
                    items: [
                      ...['a', 'b', 'c', 'd'].map((id) => ({ id, state: 'done' as const })),
                      { id: 'KAN-31', state: 'review' as const, ask: true, label: 'Animate the progress steps' },
                      { id: 'KAN-33', state: 'doing' as const, live: true, label: 'Say when a step is over' },
                      { id: 'KAN-34', state: 'todo' as const },
                      { id: 'KAN-35', state: 'todo' as const },
                    ],
                  },
                ],
              },
              {
                id: 'docs',
                label: 'Docs site',
                end: '60%',
                parts: parts(12, 2, 1, 5),
                detail: 'No milestones yet',
                spans: [{ id: 'all', open: true, from: day(-20), label: '15 tickets, no date' }],
              },
            ]}
          />
          <Text role="small" tone="muted">
            {picked().length ? `Picked: ${picked().filter(Boolean).join(', ')}` : 'Tap a span, or a block of one'}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
