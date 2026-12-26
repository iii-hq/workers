/** Children read in every way there is, for `shortChildren`: each says what it found. */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  type JSX,
  mergeProps,
  Row,
  Show,
  splitProps,
  Text,
} from '@iii-dev/native-ui'

const Said = (props: { name: string; children: unknown }) => (
  <Text testTag={props.name}>{JSON.stringify(props.children)}</Text>
)
type Parent = { a?: number; b?: number; children?: JSX.Element }

/** The getter itself, and where it stands among the others. */
function Described(props: Parent) {
  const { get, set, enumerable, configurable } = Object.getOwnPropertyDescriptor(props, 'children') ?? {}
  return (
    <Said name="described">
      {{ get: typeof get, set: typeof set, enumerable, configurable, keys: Object.keys(props) }}
    </Said>
  )
}
let reads = 0
const counted = () => {
  reads++
  return 'child'
}
/** Nothing before somebody asks, and once more each time. */
function Read(props: Parent) {
  const before = reads
  const twice = [props.children, props.children]
  return <Said name="read">{{ before, after: reads, twice }}</Said>
}
function Merged(props: Parent) {
  const all = mergeProps({ a: 1, b: 2, children: 'none' }, props)
  const { get, enumerable } = Object.getOwnPropertyDescriptor(all, 'children') ?? {}
  return <Said name="merged">{{ of: all.children, a: all.a, b: all.b, get: typeof get, enumerable }}</Said>
}
function Split(props: Parent) {
  const [mine, rest] = splitProps(props, ['children'])
  const { get } = Object.getOwnPropertyDescriptor(mine, 'children') ?? {}
  return (
    <Said name="split">{{ mine: Object.keys(mine), rest: Object.keys(rest), get: typeof get, of: mine.children }}</Said>
  )
}
const Spread = (props: Parent) => <Said name="spread">{{ ...props }}</Said>
/** Hands all of it on, children too. */
const Passed = (props: Parent) => <Column {...props} />

/** `this` in the children is the one around the JSX, as JSX has it. */
class Counter {
  name = 'counter'
  view() {
    return <Said name="this">{[this.name, [1].map(() => this.name), ((...of: number[]) => of.length)(1, 2)]}</Said>
  }
}
/** Written by hand, not by JSX: the props are whoever wrote it. */
function own(this: unknown) {
  // biome-ignore lint/complexity/noArguments: the getter's own, which an arrow function doesn't have
  const parent = { a: 7, get children() { return `${this.a} ${arguments.length}` } } // biome-ignore format: one line
  return <Said name="own">{parent.children}</Said>
}

/** The preset leaves `arguments` as it is, so that it is the getter's: none. */
function Arguments(_props: Parent) {
  // biome-ignore lint/complexity/noArguments: what is tried here
  return <Said name="arguments">{arguments.length}</Said>
}

function Root() {
  const [n, more] = createSignal(0)
  return (
    <Column testTag="page">
      <Described a={1} b={2}>
        <Text>one</Text>
      </Described>
      <Read>{counted()}</Read>
      <Merged a={5}>{`kept ${n()}`}</Merged>
      <Split a={1} b={2}>
        {n() + 1}
      </Split>
      <Spread a={1}>{n() + 2}</Spread>
      <Passed>
        <Text testTag="passed">{`passed ${n()}`}</Text>
      </Passed>
      {new Counter().view()}
      {own.call(null)}
      <Arguments a={1} />
      <Row>
        <Show when={n() > 0} fallback={<Text testTag="shown">not yet</Text>}>
          <Text testTag="shown">{`shown ${n()}`}</Text>
          <Text>beside it</Text>
        </Show>
      </Row>
      <Button testTag="more" text="More" onPress={() => more((x) => x + 1)} />
    </Column>
  )
}

defineApp({ pages: { root: Root } })
