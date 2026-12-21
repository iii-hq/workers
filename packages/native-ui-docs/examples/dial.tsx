/**
 * Dial is a day on a 24-hour face: marks at their minute (0 to 1439) and a
 * hand. With `onChange` or `onCommit` the person turns the hand; without a
 * `value` and with `now`, the hand is the clock's.
 */
import { Column, createSignal, Dial, defineApp, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

const MARKS = [
  { id: 'report', minute: 120, hue: 'teal' as const, label: 'Nightly report' },
  { id: 'invoices', minute: 480, hue: 'amber' as const, label: 'Send the invoices' },
  { id: 'backup', minute: 900, hue: 'green' as const, label: 'Back up Postgres' },
  { id: 'sessions', minute: 900, hue: 'purple' as const, label: 'Clean old sessions' },
  { id: 'sync', minute: 1080, hue: 'blue' as const, state: 'failed' as const, label: 'Sync inventory' },
]
const hhmm = (m: number) => `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`

function Root() {
  const [minute, setMinute] = createSignal(540)
  const [said, setSaid] = createSignal('Turn the hand, or tap a mark')
  return (
    <Page title="Dial">
      <Scroll weight={1}>
        <Column gap={14} padding={16} align="center">
          <Dial
            value={minute()}
            marks={MARKS}
            size={240}
            onChange={setMinute}
            onCommit={(m) => setSaid(`Let go at ${hhmm(m)}`)}
            onSelect={(id) => setSaid(MARKS.find((m) => m.id === id)?.label ?? id)}
          />
          <Text role="small" tone="muted">
            {said()}
          </Text>
          <Row gap={16}>
            <Dial now zone="UTC" size={120} marks={MARKS} />
            <Dial size={120} />
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
