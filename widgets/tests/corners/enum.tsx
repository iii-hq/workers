import { Button, Column, createSignal, Text } from '@iii-dev/native-ui'

enum Kind {
  Off,
  On,
}

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Text>{Kind[n() % 2]}</Text>
    </Column>
  )
}
