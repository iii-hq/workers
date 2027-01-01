import { Band, Card, Chart, Column, createSignal, Show, Text, Tiles, useCall, useObserve } from '@iii-dev/native-ui'

interface Sale {
  sold: number
  hoped: number
  days: { name: string; sold: number }[]
  /** How many got to each step, the first the largest. */
  steps: { name: string; people: number }[]
}

const BLOCKS = ['sold', 'days', 'steps']
// One under the other, and two side by side where there is room.
const LAYOUTS = [
  { rows: [{ each: BLOCKS, min: 280 }] },
  { from: 560, rows: [{ cells: [{ tiles: ['sold'] }, { tiles: ['days'] }] }, { cells: [{ tiles: ['steps'] }] }] },
]

const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

export default function Main(props: { place: string }) {
  const [sale, { mutate }] = useCall<Sale>('shop::sale', () => ({ name: 'winter' }))
  useObserve<Sale>('shop::on-sale', () => ({ args: { name: 'winter' } }), mutate)
  const [day, setDay] = createSignal<number | null>(null)

  const sold = () => sale()?.days.map((one) => one.sold) ?? []
  const best = () => sold().indexOf(Math.max(...sold()))
  const names = () => sale()?.days.map((one) => one.name) ?? []
  // The step after which the largest part of its people is gone.
  const worst = () => {
    const steps = sale()?.steps ?? []
    const gone = steps.map(({ people }, at) => people && 1 - (steps[at + 1]?.people ?? people) / people)
    const most = Math.max(...gone)
    return most > 0 && steps[gone.indexOf(most)]?.name
  }

  const Total = (its: { now: Sale }) => (
    <Column gap={2}>
      <Text role="display">{grouped(its.now.sold)}</Text>
      <Text>sold in {its.now.days.length} days</Text>
    </Column>
  )

  return (
    <Show when={sale()} fallback={<Text tone="muted">{sale.error ? sale.error.message : 'Reading the sale…'}</Text>}>
      {(now) => (
        // The card in the conversation is the answer in small. The page is all of it.
        <Show when={props.place === 'page'} fallback={<Total now={now()} />}>
          <Tiles ids={BLOCKS} layouts={LAYOUTS} gap={12}>
            <Band testTag="sold" padding={24} gap={16}>
              <Total now={now()} />
              <Text>{grouped(Math.max(0, now().hoped - now().sold))} short of what you hoped for</Text>
            </Band>
            <Card testTag="days" gap={12}>
              <Text role="title">
                {best() < 0
                  ? 'No day yet'
                  : `${names()[day() ?? best()]} sold ${grouped(sold()[day() ?? best()] ?? 0)}`}
              </Text>
              <Chart kind="bar" series={sold()} labels={names()} selected={day()} onSelect={setDay} axes height={180} />
            </Card>
            <Card testTag="steps" gap={12}>
              <Text role="title">{worst() ? `Most leave at “${worst()}”` : 'Nobody left on the way yet'}</Text>
              <Chart
                kind="bar"
                series={now().steps.map((step) => step.people)}
                labels={now().steps.map((step) => step.name)}
                axes
                values
                height={180}
              />
            </Card>
          </Tiles>
        </Show>
      )}
    </Show>
  )
}
