import { Badge, Button, Column, createSignal, Text } from '@iii-dev/native-ui'

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      {n() > 1 ? <Text>many {n()}</Text> : <Badge>{n()}</Badge>}
    </Column>
  )
}
