import { Button, Column, createSignal, Text } from '@iii-dev/native-ui'

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <Text>
        Two words
        on lines {n()} {'  '}
        end
      </Text>
      <Text text={"a \"quoted\" one"} />
      <Text a11yLabel="é &lt; ü">&nbsp;&copy; 2026</Text>
    </Column>
  )
}
