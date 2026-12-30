/**
 * Three vans, each on a road of its own: where it is, when its last parcel is
 * due and when it gets there. The one that is late can hand a stop to another
 * van, and both roads change at once. A larger window draws the town, a
 * square at a time, with the vans on its streets.
 */
import {
  Badge,
  type Block,
  Blocks,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  Index,
  iii,
  onCleanup,
  onMount,
  Page,
  Road,
  Row,
  Scroll,
  Show,
  Text,
  Timeline,
} from '@iii-dev/native-ui'

const MIN = 60_000

interface Van {
  id: string
  driver: string
  hue: Hue
  streets: string
  done: number
  stops: number
  /** The corners it turns at, over the town's squares. */
  way: [number, number][]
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
    way: [
      [16, 12],
      [16, 17],
      [2, 17],
      [2, 12],
      [9, 12],
      [9, 7],
      [2, 7],
      [2, 2],
      [9, 2],
    ],
    done: 7,
    stops: 16,
    left: 140,
    due: 120,
    lands: 158,
  },
  {
    id: 'bo',
    driver: 'Bo',
    hue: 'blue',
    streets: 'University',
    way: [
      [16, 12],
      [23, 12],
      [23, 17],
      [37, 17],
      [37, 12],
      [30, 12],
      [30, 14],
    ],
    done: 11,
    stops: 15,
    left: 155,
    due: 110,
    lands: 74,
  },
  {
    id: 'mina',
    driver: 'Mina',
    hue: 'teal',
    streets: 'North hills',
    way: [
      [16, 12],
      [16, 2],
      [23, 2],
      [23, 7],
      [37, 7],
      [37, 2],
      [30, 2],
    ],
    done: 9,
    stops: 13,
    left: 120,
    due: 130,
    lands: 124,
  },
]

/** It is always two in the afternoon here: the zone where it is now. */
const OPENED = new Date()
const AHEAD = 14 - OPENED.getUTCHours()
const ZONE = `Etc/GMT${AHEAD > 0 ? '-' : '+'}${Math.abs(AHEAD)}`
const clock = (inMinutes: number) => {
  const all = 14 * 60 + OPENED.getUTCMinutes() + inMinutes
  return `${Math.floor(all / 60)}:${String(all % 60).padStart(2, '0')}`
}

/** The town, 40 squares by 22: its streets, two parks, the river and the depot in the middle. */
const TOWN = [40, 22] as const
const STREETS = { x: [2, 9, 16, 23, 30, 37], y: [2, 7, 12, 17] }
function townAt(x: number, y: number): Block {
  if (x === 16 && y === 12) return { state: 'done' }
  if (y > 18) return { state: 'review', hue: 'blue' }
  if (STREETS.x.includes(x) || STREETS.y.includes(y)) return { state: 'review' }
  if ((x > 23 && x < 30 && y > 2 && y < 7) || (x > 2 && x < 9 && y > 12 && y < 17))
    return { state: 'review', hue: 'green' }
  return { state: 'todo' }
}
/** Every square of a way, corner to corner. */
const squares = (way: Van['way']) =>
  way.flatMap(([x, y], i) => {
    const [toX, toY] = way[i + 1] ?? [x, y]
    const long = Math.abs(toX - x) + Math.abs(toY - y)
    return Array.from({ length: i === way.length - 1 ? 1 : long }, (_, k) => [
      x + Math.sign(toX - x) * k,
      y + Math.sign(toY - y) * k,
    ])
  })
/** The largest square, up to 19, that fits so many of them in a room: 3 between small ones, 4 from 16 on. */
const sideFor = (room: number, many: number) => {
  const side = Math.min(19, Math.floor((room - (many - 1) * 4) / many))
  return side >= 16 ? side : Math.max(6, Math.min(15, Math.floor((room - (many - 1) * 3) / many)))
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

  /** A computer's window has room for the town. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const side = () =>
    Math.min(sideFor(iii.env.width - (roomy() ? 382 : 32), TOWN[0]), sideFor(tall() - (roomy() ? 200 : 0), TOWN[1]))
  const [picked, setPicked] = createSignal<string | null>(null)
  /** Quarters of the way to the next stop. */
  const [part, setPart] = createSignal(0)
  onMount(() => {
    const timer = setInterval(() => {
      setPart((n) => (n + 1) % 4)
      if (part() > 0) return
      const going = vans().filter((v) => v.done < v.stops - 1)
      const next = going[Math.floor(Math.random() * going.length)]
      if (next) setVans(vans().map((v) => (v.id === next.id ? { ...v, done: v.done + 1 } : v)))
    }, 1500)
    onCleanup(() => clearInterval(timer))
  })
  const town = createMemo(() => {
    const drawn = new Map<string, Block>()
    for (const v of vans()) {
      const way = squares(v.way)
      const at = Math.floor(((v.done + part() / 4) / v.stops) * (way.length - 1))
      const quiet = picked() !== null && picked() !== v.id
      way.forEach(([x, y], i) => {
        if (i > 0 && i <= at) drawn.set(`${x} ${y}`, { state: quiet ? 'review' : 'done', hue: v.hue })
      })
      for (let stop = v.done + 1; stop <= v.stops; stop++) {
        const [x, y] = way[Math.round((stop / v.stops) * (way.length - 1))]
        drawn.set(`${x} ${y}`, { state: quiet ? 'review' : 'doing', hue: v.hue, label: `A stop of ${v.driver}` })
      }
      const [x, y] = way[at]
      drawn.set(`${x} ${y}`, { state: 'done', live: true, label: v.driver })
    }
    return Array.from({ length: TOWN[1] }, (_, y) =>
      Array.from({ length: TOWN[0] }, (_, x) => drawn.get(`${x} ${y}`) ?? townAt(x, y)),
    )
  })
  const Drivers = () => (
    <For each={vans()}>
      {(v) => (
        <Card
          weight={1}
          gap={10}
          tone={late(v) > 0 ? 'attention' : 'default'}
          selected={picked() === v.id}
          onPress={() => setPicked(picked() === v.id ? null : v.id)}
        >
          <Row gap={8}>
            <Column weight={1} gap={0}>
              <Text role="heading">{v.driver}</Text>
              <Text role="small" tone="muted">
                {v.streets}
              </Text>
            </Column>
            <Badge variant={late(v) > 0 ? 'warn' : 'ok'}>{late(v) > 0 ? `${late(v)} min late` : 'On time'}</Badge>
          </Row>
          <Blocks
            label={`${v.done} of ${v.stops} stops`}
            hue={v.hue}
            items={Array.from({ length: v.stops }, (_, i) => ({
              state: i < v.done ? 'done' : i === v.done ? 'doing' : 'todo',
            }))}
          />
          <Column weight={1} />
          <Row justify="spaceBetween">
            <Text role="small" tone="muted">{`Back at ${clock(v.lands)}, due ${clock(v.due)}`}</Text>
            <Button small kind="primary" visible={late(v) > 0} onPress={() => help(v)}>
              Give two away
            </Button>
          </Row>
        </Card>
      )}
    </For>
  )

  const Small = () => (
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={20} padding={16} align="stretch">
        <Column weight={1} gap={14} justify="spaceBetween">
          <Column gap={side() >= 16 ? 4 : 3} align="center">
            <Index each={town()}>
              {(row) => (
                <Row>
                  <Blocks size="square" side={side()} label="A row of the town" items={row()} />
                </Row>
              )}
            </Index>
          </Column>
          <Show when={roomy()}>
            <Timeline
              now
              nowLabel="Now"
              labelWidth={84}
              zone={ZONE}
              from={now - 160 * MIN}
              to={now + 200 * MIN}
              tracks={vans().map((v) => ({
                id: v.id,
                label: v.driver,
                hue: v.hue,
                spans: [
                  {
                    id: v.id,
                    from: now - v.left * MIN,
                    to: now + v.due * MIN,
                    due: now + v.due * MIN,
                    lands: now + v.lands * MIN,
                    parts: [
                      { state: 'done' as const, value: v.done },
                      { state: 'todo' as const, value: v.stops - v.done },
                    ],
                  },
                ],
              }))}
            />
          </Show>
          <Show when={!roomy()}>
            <Row weight={1} gap={10} align="stretch">
              <Drivers />
            </Row>
          </Show>
        </Column>
        <Column width={330} gap={12} visible={roomy()}>
          <Column gap={0} padding={[0, 0, 4, 0]}>
            <Text role="display" size={72}>
              {String(parcels())}
            </Text>
            <Text tone="muted">{`of ${total()} parcels are home`}</Text>
          </Column>
          <Drivers />
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Deliveries" subtitle={`Today, ${clock(0)}`}>
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
