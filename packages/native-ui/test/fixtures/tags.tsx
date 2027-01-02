/** A tag on each kind of thing, for `dropTestTags`: what only shows, what takes a hand, and what the build can't tell. */
import {
  Button,
  Column,
  createList,
  createSignal,
  defineApp,
  Image,
  List,
  Row,
  Scroll,
  Text,
  TextField,
  Text as Words,
} from '@iii-dev/native-ui'

/** The app's own, under the name of one of the SDK's. */
const Card = (props: { testTag: string; onPress: () => void }) => (
  <Button testTag={props.testTag} text="own" onPress={props.onPress} />
)
/** Hands its tag on: to a Text, which shows, and to a Scroll, which moves. */
const Said = (props: { testTag: string }) => <Text testTag={props.testTag}>said</Text>
const Long = (props: { testTag: string }) => (
  <Scroll testTag={props.testTag} height={40}>
    <Text>long</Text>
  </Scroll>
)
/** Hands on whatever it is given: the build can't tell what that is, and the app can. */
const Quiet = (props: Parameters<typeof Text>[0]) => <Text role="small" {...props} />

function Root() {
  const [n, more] = createSignal(0)
  const add = () => more((x) => x + 1)
  const spread = { onPress: add }
  const rows = createList({ key: 'id', items: [{ id: 'a' }] })
  return (
    <Column testTag="page">
      <Row testTag={`row-${n()}`} a11yLabel="A row">
        <Text testTag="shown" role="title">{`${n()} times`}</Text>
        <Words testTag="renamed">renamed</Words>
        <Text testTag="pressed" onPress={add}>
          press
        </Text>
        <Text testTag="spread" {...spread}>
          spread
        </Text>
      </Row>
      <Said testTag="handed-to-text" />
      <Long testTag="handed-to-scroll" />
      <Quiet testTag="handed-by-spread">quiet</Quiet>
      <Quiet testTag="handed-with-press" onPress={add}>
        quiet
      </Quiet>
      <Scroll testTag="scroll" height={40}>
        <Text>scroll</Text>
      </Scroll>
      <List testTag="list" height={40} source={rows} templates={[() => <Text>row</Text>]} />
      <TextField testTag="field" value="" />
      <Image testTag="picture" src="data:image/png;base64,iVBORw0KGgo=" />
      <Button testTag="button" text="Add" onPress={add} />
      <Card testTag="own-card" onPress={add} />
    </Column>
  )
}

defineApp({ pages: { root: Root } })
