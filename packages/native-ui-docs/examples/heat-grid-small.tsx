/**
 * `cell` makes a HeatGrid small: squares with no words, as many of the last
 * weeks as fit. The rows and the columns are still named, for the readout and
 * a screen reader. `ink` counts things that have a colour each; `ahead` is a
 * day that hasn't come.
 */
import { Card, Column, createSignal, defineApp, HeatGrid, Page, Scroll, Text } from '@iii-dev/native-ui'

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const WEEKS = 16
const TODAY = 1
const done = (r: number, c: number) => (r > 4 ? 0 : ((r * 5 + c * 3) % 7) + (c > 12 ? 1 : 0))
const cells = DAYS.flatMap((_, r) =>
  Array.from({ length: WEEKS }, (_, c) => ({
    r,
    c,
    ahead: c === WEEKS - 1 && r > TODAY,
    level: done(r, c) / 7,
    label: `${done(r, c)} done`,
  })),
)
const columns = Array.from({ length: WEEKS }, (_, i) => (i === WEEKS - 1 ? 'this week' : `${WEEKS - 1 - i} weeks ago`))

function Root() {
  const [cell, setCell] = createSignal<readonly [number, number] | null>(null)
  const says = () => {
    const at = cell()
    return at ? `${DAYS[at[0]]}, ${columns[at[1]]}: ${done(at[0], at[1])} done` : 'Tap a day'
  }
  return (
    <Page title="Tickets done">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Card gap={10}>
            <HeatGrid
              a11yLabel="Tickets done each day, 16 weeks"
              rows={DAYS}
              columns={columns}
              cells={cells}
              cell={14}
              ink
              selected={cell()}
              onSelect={(r, c) => setCell([r, c])}
            />
            <Text role="small" tone="muted">
              {says()}
            </Text>
          </Card>
          <HeatGrid a11yLabel="The same, in a hue" rows={DAYS} columns={columns} cells={cells} cell={10} hue="teal" />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
