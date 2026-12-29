/** Choices in JSX, between values and between elements, and letters outside ASCII, for `shortChildren`. */
import { Button, Column, createSignal, defineApp, Row, Text } from '@iii-dev/native-ui'

const [n, setN] = createSignal(0)
let asked = 0
let made = 0
const over = (least: number) => {
  asked++
  return n() >= least
}
/** Counts how often it is made: with its place in a choice it stays while the answer does. */
const Made = (props: { name: string }) => {
  made++
  return <Text testTag={props.name}>{`${props.name}, element ${made}`}</Text>
}

defineApp({
  pages: {
    root: () => (
      <Column gap={over(2) ? 16 : 8} padding={n() > 1 ? [1, 2, 3, 4] : 5}>
        <Text testTag="text" tone={n() > 3 ? 'danger' : n() > 1 ? 'warning' : undefined} maxLines={n() ? -(-2) : 1}>
          {n() > 1 ? `more: ${n()}` : 'It isn’t many… · é ñ 日本 🙂 \u{1F600} \ud83d'}
        </Text>
        <Row testTag="element">{n() > 1 ? <Made name="many" /> : <Made name="few" />}</Row>
        <Row testTag="either">{n() > 1 ? <Made name="some" /> : 'none'}</Row>
        <Text testTag="matches">{String(/^[\u2019\u{1F600}-\u{1F64F}]$/u.test('🙂'))}</Text>
        <Text testTag="asked">{`${n() >= 0 && asked}`}</Text>
        <Button testTag="more" onPress={() => setN(n() + 1)}>
          More
        </Button>
      </Column>
    ),
  },
})
