import { Button, Column, createSignal, mergeProps, Show, Text } from '@iii-dev/native-ui'

function Panel(props: { title?: string; children?: unknown }) {
  const all = mergeProps({ title: 'none' }, props)
  return (
    <Column>
      <Text>{all.title}</Text>
      {props.children as never}
    </Column>
  )
}

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Panel title={String(n())}>
        <Text>in {n()}</Text>
        <Show when={n() > 1} fallback="few">
          many
        </Show>
      </Panel>
    </Column>
  )
}
