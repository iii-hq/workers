import { Button, Column, createSignal, iii, Text, useCall, useObserve } from '@iii-dev/native-ui'

export default function Main(props: { place: string; width(): number }) {
  const [day, setDay] = createSignal('monday')
  const [orders, { refetch, mutate }] = useCall<{ count: number }>('orders::count', () => ({ day: day() }))
  const [event, setEvent] = createSignal('none')
  useObserve<{ count: number } | null>(
    'orders::on-placed',
    () => ({ args: { shop: 'acme' }, filters: { status: 'placed' } }),
    (placed) => {
      setEvent(placed ? String(placed.count) : 'nothing')
      if (placed) mutate(placed)
    },
  )
  const [said, setSaid] = createSignal('')
  const cancel = () =>
    iii.call<null>('orders::cancel').then(
      (value) => setSaid(`answered ${value}`),
      (error) => setSaid(`${error.name} ${error.code}: ${error.message} ${error.retryMs ?? ''}`),
    )
  return (
    <Column>
      <Text>
        place: {props.place} {props.width()}
      </Text>
      <Text>orders: {orders()?.count ?? (orders.error ? `failed: ${orders.error.code}` : 'reading')}</Text>
      <Text>event: {event()}</Text>
      <Text>said: {said()}</Text>
      <Button text="Tuesday" onPress={() => setDay('tuesday')} />
      <Button text="Read again" onPress={refetch} />
      <Button text="Cancel" onPress={cancel} />
    </Column>
  )
}
