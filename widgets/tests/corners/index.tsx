import { Button, Column, createSignal, Index, Text } from '@iii-dev/native-ui'

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Index each={Array.from({ length: n() }, (_, i) => i * 2)}>
        {(x, i) => (
          <Text>
            {i}: {x()}
          </Text>
        )}
      </Index>
    </Column>
  )
}
