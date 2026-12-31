/**
 * The bakery of the playground's written run: what is about to run out comes
 * first, with the button that puts more in the oven, and people keep buying.
 */
import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  Icon,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

interface Bread {
  name: string
  hue: Hue
  price: number
  /** Sold since six, on the shelf, in the oven. */
  sold: number
  left: number
  oven: number
  batch: number
  /** How many go in an hour. */
  pace: number
}
const BREADS: Bread[] = [
  { name: 'Croissant', hue: 'amber', price: 2.4, sold: 83, left: 7, oven: 0, batch: 24, pace: 26 },
  { name: 'Sourdough', hue: 'rose', price: 6.5, sold: 31, left: 12, oven: 0, batch: 10, pace: 9 },
  { name: 'Cinnamon roll', hue: 'purple', price: 3.2, sold: 44, left: 19, oven: 0, batch: 18, pace: 14 },
  { name: 'Rye loaf', hue: 'teal', price: 5.8, sold: 12, left: 16, oven: 0, batch: 8, pace: 3 },
]
const HOURS = ['6:00', '6:30', '7:00', '7:30', '8:00', '8:30', '9:00', '9:30']
const SALES = [6, 15, 28, 41, 37, 22, 13, 8]

const minutes = (b: Bread) => Math.round((b.left / b.pace) * 60)
const until = (min: number) => (min < 60 ? `${min} min` : `${Math.floor(min / 60)} h ${min % 60} min`)

function Root() {
  const [breads, setBreads] = createSignal(BREADS)
  const change = (name: string, to: (b: Bread) => Partial<Bread>) =>
    setBreads(breads().map((b) => (b.name === name ? { ...b, ...to(b) } : b)))
  onMount(() => {
    const timer = setInterval(() => {
      const open = breads().filter((b) => b.left > 0)
      const next = open[Math.floor(Math.random() * open.length)]
      if (next) change(next.name, (b) => ({ sold: b.sold + 1, left: b.left - 1 }))
    }, 2600)
    onCleanup(() => clearInterval(timer))
  })
  const bake = (b: Bread) => {
    change(b.name, () => ({ oven: b.batch }))
    iii.ui.toast(`${b.batch} of ${b.name.toLowerCase()} in the oven`)
    setTimeout(() => change(b.name, (now) => ({ left: now.left + now.oven, oven: 0 })), 6000)
  }
  /** The one that runs out first, of those with none in the oven. */
  const first = createMemo(
    () =>
      breads()
        .filter((b) => !b.oven)
        .sort((a, b) => minutes(a) - minutes(b))[0],
  )
  const total = createMemo(() => breads().reduce((sum, b) => sum + b.sold, 0))
  const earned = createMemo(() => [...breads()].sort((a, b) => b.sold * b.price - a.sold * a.price))

  return (
    <Page title="The bakery" subtitle="Saturday, 9:40">
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['next', 'shelf', 'morning', 'money']}
            layouts={[
              { rows: [{ each: ['next', 'shelf', 'morning', 'money'], min: 300 }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { w: 4, tiles: ['next', 'morning'] },
                      { w: 5, tiles: ['shelf', 'money'] },
                    ],
                  },
                ],
              },
            ]}
          >
            <Card gap={6} tone={first() && minutes(first()) < 30 ? 'attention' : 'default'}>
              <Icon name="flame" size={26} hue={first()?.hue ?? 'amber'} />
              <Text role="display" size={44}>
                {first() ? until(minutes(first())) : 'All is baking'}
              </Text>
              <Text tone="secondary">
                {first() ? `and the last ${first().name.toLowerCase()} is gone` : 'Nothing runs out for now'}
              </Text>
              <Button kind="primary" icon="flame" visible={!!first()} onPress={() => bake(first())}>
                {`Bake ${first()?.batch ?? 0} more`}
              </Button>
            </Card>
            <Card gap={14}>
              <Text role="strong">On the shelf</Text>
              <For each={breads()}>
                {(b) => (
                  <Row gap={12}>
                    <Column weight={1} gap={5}>
                      <Row justify="spaceBetween">
                        <Text>{b.name}</Text>
                        <Text role="smallStrong" tone={b.left < 8 && !b.oven ? 'warning' : 'default'}>
                          {b.oven ? `${b.left} and ${b.oven} baking` : `${b.left} left`}
                        </Text>
                      </Row>
                      <Meter
                        values={[b.left, b.oven]}
                        hues={[b.hue, b.hue]}
                        states={['done', 'doing']}
                        labels={['On the shelf', 'In the oven']}
                        max={44}
                      />
                    </Column>
                    <Button small enabled={!b.oven} loading={!!b.oven} onPress={() => bake(b)}>
                      Bake
                    </Button>
                  </Row>
                )}
              </For>
            </Card>
            <Card gap={8}>
              <Row justify="spaceBetween">
                <Text role="strong">This morning</Text>
                <Text role="small" tone="muted">{`${total()} sold`}</Text>
              </Row>
              <Chart
                kind="bar"
                height={130}
                series={SALES}
                hues={['amber']}
                labels={HOURS}
                selected={3}
                axes
                yLabels={false}
                a11yLabel="Sold by the half hour, most at 7:30"
              />
            </Card>
            <Card gap={12}>
              <Text role="strong">What it earned</Text>
              <For each={earned()}>
                {(b) => (
                  <Row gap={10}>
                    <Text role="small" width={92}>
                      {b.name}
                    </Text>
                    <Meter
                      weight={1}
                      values={[b.sold * b.price]}
                      hues={[b.hue]}
                      labels={[b.name]}
                      max={earned()[0].sold * earned()[0].price}
                    />
                    <Text role="smallStrong" width={44} align="end">
                      {`$${Math.round(b.sold * b.price)}`}
                    </Text>
                  </Row>
                )}
              </For>
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
