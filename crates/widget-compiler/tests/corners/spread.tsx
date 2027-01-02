import { Button, Column, createSignal, Text } from '@iii-dev/native-ui'

const look = () => ({ tone: 'muted' as const, role: 'small' as const })

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Text {...look()} maxLines={n() + 1}>
        x
      </Text>
      <Text role="body" {...look()} text={`${n()}`} />
    </Column>
  )
}
