import { Chart, Column, createSignal, For, Row, Segmented, Show, Stat, Text, useCall } from '@iii-dev/native-ui'

interface Orders {
  days: string[]
  orders: number[]
  best: { name: string; orders: number }[]
}

const WEEKS = [1, 4, 12]

// 1240 as 1,240: the app's script engine groups no digits.
const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

export default function Main(props: { width(): number }) {
  const [span, setSpan] = createSignal(0)
  const [data] = useCall<Orders>('orders::by-day', () => ({ weeks: WEEKS[span()] ?? 1 }))
  const total = () => data()?.orders.reduce((sum, day) => sum + day, 0) ?? 0

  return (
    <Column gap={16}>
      <Segmented options={['Week', 'Month', 'Quarter']} selected={span()} onSelect={setSpan} />
      <Show
        when={data()}
        fallback={<Text tone="muted">{data.error ? data.error.message : 'Reading the orders…'}</Text>}
      >
        {(now) => (
          <Column gap={16}>
            <Stat label="Orders" value={grouped(total())} />
            <Chart kind="bar" series={now().orders} labels={now().days} hues={['green']} axes height={160} />
            {/* The list only where there is room for it. */}
            <Show when={props.width() > 320}>
              <Column gap={8}>
                <For each={now().best.slice(0, 3)}>
                  {(item) => (
                    <Row gap={12}>
                      <Text weight={1}>{item.name}</Text>
                      <Text tone="muted">{item.orders}</Text>
                    </Row>
                  )}
                </For>
              </Column>
            </Show>
          </Column>
        )}
      </Show>
    </Column>
  )
}
