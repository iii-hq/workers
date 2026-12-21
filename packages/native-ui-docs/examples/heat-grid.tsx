/**
 * HeatGrid is named rows by named columns, a colour per cell: a `level`
 * (0 to 1), `dots` of hues, a `tone`. A cell not in `cells` is empty;
 * `label` is what a screen reader and the readout say.
 */
import { Column, createSignal, defineApp, HeatGrid, Page, Scroll, Text } from '@iii-dev/native-ui'

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const HOURS = Array.from({ length: 24 }, (_, h) => String(h).padStart(2, '0'))
const STARTS: [number, 'teal' | 'amber' | 'green' | 'purple'][] = [
  [2, 'teal'],
  [8, 'amber'],
  [15, 'green'],
  [15, 'purple'],
]

function Root() {
  const [cell, setCell] = createSignal<readonly [number, number]>([0, 15])
  const cells = DAYS.flatMap((day, r) =>
    HOURS.map((hour, c) => {
      const dots = STARTS.filter(([h]) => h === c).map(([, hue]) => hue)
      return {
        r,
        c,
        dots,
        tone: dots.length > 1 ? ('warning' as const) : undefined,
        label: `${day} ${hour}:00, ${dots.length} starts`,
      }
    }).filter((x) => x.dots.length),
  )
  const load = Array.from({ length: 7 * 12 }, (_, i) => ({
    r: Math.floor(i / 12),
    c: i % 12,
    level: ((i * 37) % 100) / 100,
  }))
  return (
    <Page title="HeatGrid">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <HeatGrid rows={DAYS} columns={HOURS} cells={cells} selected={cell()} onSelect={(r, c) => setCell([r, c])} />
          <Text role="small" tone="muted">{`${DAYS[cell()[0]]} ${HOURS[cell()[1]]}:00`}</Text>
          <HeatGrid rows={DAYS} columns={Array.from({ length: 12 }, (_, i) => HOURS[i * 2])} cells={load} hue="teal" />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
