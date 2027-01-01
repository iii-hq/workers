import { Button, Column, createSignal, Show, Text, useCall } from '@iii-dev/native-ui'

function Count() {
  const [orders, { refetch }] = useCall<{ count: number }>('orders::count')
  return (
    <>
      <Text>orders: {orders()?.count ?? 'reading'}</Text>
      <Button text="Read again" onPress={refetch} />
    </>
  )
}

export default function Main() {
  const [open, setOpen] = createSignal(true)
  return (
    <Column>
      <Show when={open()}>
        <Count />
      </Show>
      <Button text="Close" onPress={() => setOpen(false)} />
    </Column>
  )
}
