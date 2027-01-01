import { Button, Column, createSignal, Text } from '@iii-dev/native-ui'

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <>
        <Text>a</Text>
        {n()}
        <Text>b &amp; c</Text>
      </>
    </Column>
  )
}
