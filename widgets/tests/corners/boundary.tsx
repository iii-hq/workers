import { Button, Column, createMemo, createSignal, ErrorBoundary, Text } from '@iii-dev/native-ui'

function Bad(props: { n: number }) {
  const small = createMemo(() => {
    if (props.n > 1) throw new Error('too many')
    return props.n
  })
  return <Text>{small()}</Text>
}

export default function Main() {
  const [n, setN] = createSignal(0)
  return (
    <Column gap={8}>
      <Button testTag="go" text={`Add ${n()}`} onPress={() => setN(n() + 1)} />
      <ErrorBoundary fallback={(error) => <Text>{String(error.message)}</Text>}>
        <Bad n={n()} />
      </ErrorBoundary>
    </Column>
  )
}
