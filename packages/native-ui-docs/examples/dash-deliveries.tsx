/**
 * Three vans, each on a road of its own: where it is, when its last parcel is
 * due and when it gets there. The one that is late can hand a stop to another
 * van, and both roads change at once.
 */
import {
  Badge,
  Blocks,
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  Page,
  Road,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const MIN = 60_000

interface Van {
  id: string
  driver: string
  hue: Hue
  streets: string
  done: number
  stops: number
  /** Minutes since it left, until its last parcel is due, and until it gets there. */
  left: number
  due: number
  lands: number
}

const VANS: Van[] = [
  {
    id: 'ines',
    driver: 'Inês',
    hue: 'amber',
    streets: 'Harbour and old town',
    done: 7,
    stops: 16,
    left: 140,
    due: 120,
    lands: 158,
  },
  { id: 'bo', driver: 'Bo', hue: 'blue', streets: 'University', done: 11, stops: 15, left: 155, due: 110, lands: 74 },
  {
    id: 'mina',
    driver: 'Mina',
    hue: 'teal',
    streets: 'North hills',
    done: 9,
    stops: 13,
    left: 120,
    due: 130,
    lands: 124,
  },
]

const clock = (inMinutes: number) => {
  const all = 14 * 60 + 5 + inMinutes
  return `${Math.floor(all / 60)}:${String(all % 60).padStart(2, '0')}`
}

function Root() {
  const now = Date.now()
  const [vans, setVans] = createSignal(VANS)
  const late = (v: Van) => v.lands - v.due
  const parcels = () => vans().reduce((n, v) => n + v.done, 0)
  const total = () => vans().reduce((n, v) => n + v.stops, 0)

  /** The van with the most time to spare takes two of its stops. */
  const help = (from: Van) => {
    const to = [...vans()].sort((a, b) => late(a) - late(b))[0]
    setVans(
      vans().map((v) =>
        v.id === from.id
          ? { ...v, stops: v.stops - 2, lands: v.lands - 24 }
          : v.id === to.id
            ? { ...v, stops: v.stops + 2, lands: v.lands + 17 }
            : v,
      ),
    )
    iii.ui.toast(`${to.driver} takes two stops from ${from.driver}`)
  }

  return (
    <Page title="Deliveries" subtitle="Today, 14:05">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Row align="end" gap={10}>
            <Text role="display" size={56}>
              {String(parcels())}
            </Text>
            <Text tone="muted" padding={[0, 0, 10, 0]}>{`of ${total()} parcels are home`}</Text>
          </Row>
          <For each={vans()}>
            {(v) => (
              <Card gap={12} tone={late(v) > 0 ? 'attention' : 'default'}>
                <Row gap={8}>
                  <Column weight={1} gap={1}>
                    <Text role="strong">{v.driver}</Text>
                    <Text role="small" tone="muted">
                      {v.streets}
                    </Text>
                  </Column>
                  <Badge variant={late(v) > 0 ? 'warn' : 'ok'}>{late(v) > 0 ? `${late(v)} min late` : 'On time'}</Badge>
                </Row>
                <Road
                  label={`${v.driver} is due at ${clock(v.due)} and gets there at ${clock(v.lands)}`}
                  hue={v.hue}
                  from={now - v.left * MIN}
                  due={now + v.due * MIN}
                  lands={now + v.lands * MIN}
                  words={{ now: 'Now', due: clock(v.due), lands: clock(v.lands) }}
                />
                <Blocks
                  label={`${v.done} of ${v.stops} stops`}
                  hue={v.hue}
                  items={Array.from({ length: v.stops }, (_, i) => ({
                    state: i < v.done ? 'done' : i === v.done ? 'doing' : 'todo',
                    live: i === v.done,
                  }))}
                />
                <Button small kind="primary" visible={late(v) > 0} onPress={() => help(v)}>
                  Give two stops away
                </Button>
              </Card>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
