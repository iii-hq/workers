import { Button, Column, createSignal, For, Switch, Text } from '@iii-dev/native-ui'

function Dynamic(props: { n: number }) {
  const rows = () => Array.from({ length: props.n }, (_, i) => ({ id: i }))
  return (
    <For each={rows()} fallback={<Text>none</Text>}>
      {(row, at) => (
        <Text tone={row.id === at() ? 'muted' : undefined} visible={props.n < 9}>
          {row.id}
        </Text>
      )}
    </For>
  )
}

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Switch checked={n() % 2 === 1} label="odd" onChange={() => setN(n() + 1)} />
      <Dynamic n={n()} />
    </Column>
  )
}
