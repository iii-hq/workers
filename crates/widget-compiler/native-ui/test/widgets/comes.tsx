import { Button, Column, createEffect, createSignal, iii, Text, useCall, useObserve } from '@iii-dev/native-ui'

interface Orders {
  count: number
}

/** What is read while it goes out of sight and comes back. */
export default function Main() {
  const [open, setOpen] = createSignal(true)
  const [orders, { refetch, mutate }] = useCall<Orders>('orders::count', undefined, { enabled: open })
  useObserve<Orders>('orders::on-placed', () => ({}), mutate)
  // How often it said that it loads, which is a flash where a widget draws that.
  const [loads, setLoads] = createSignal(0)
  createEffect(() => {
    if (orders.loading) setLoads((n) => n + 1)
  })
  // One that looks by itself whether it is in sight.
  const [own] = useCall<Orders>('orders::own', () => (iii.env.visible ? {} : undefined))
  return (
    <Column>
      <Text>orders: {orders()?.count ?? 'reading'}</Text>
      <Text>fails: {orders.error?.code ?? 'no'}</Text>
      <Text>loads: {loads()}</Text>
      <Text>loading: {orders.loading ? 'yes' : 'no'}</Text>
      <Text>own: {own()?.count ?? 'reading'}</Text>
      <Button text="Read again" onPress={refetch} />
      <Button text="Turn" onPress={() => setOpen(!open())} />
    </Column>
  )
}
