import { Button, Column, createSignal, iii, Text } from '@iii-dev/native-ui'

let last: unknown
const kept = (node: unknown) => {
  last = node
}

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Text ref={kept}>a function</Text>
      <Text ref={last}>a name</Text>
      <Button text="last" onPress={() => iii.ui.toast(typeof last)} />
    </Column>
  )
}
