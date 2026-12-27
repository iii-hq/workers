/** Props read in every way there is, for `shortChildren`: each says what it found. */
import {
  Button,
  Column,
  createEffect,
  createSignal,
  defineApp,
  ErrorBoundary,
  mergeProps,
  Show,
  splitProps,
  Text,
} from '@iii-dev/native-ui'

const Said = (props: { name: string; of: unknown }) => <Text testTag={props.name}>{JSON.stringify(props.of)}</Text>
type Props = { a?: unknown; b?: unknown; c?: unknown; 'data-d'?: unknown; children?: unknown }
const get = (of: object, name: string) => typeof Object.getOwnPropertyDescriptor(of, name)?.get

function Shape(props: Props) {
  const all = Object.getOwnPropertyDescriptor(props, 'a') ?? {}
  return (
    <Said
      name="shape"
      of={{
        keys: Object.keys(props).sort(),
        has: ['a', 'b', 'c', 'data-d', 'e'].filter((k) => k in props),
        own: Object.keys(props).includes('a'),
        a: [typeof all.get, typeof all.set, all.enumerable, all.configurable],
        b: get(props, 'b'),
      }}
    />
  )
}
let reads = 0
const counted = () => {
  reads++
  return reads
}
/** Nothing before somebody asks, and once more each time. */
function Read(props: Props) {
  const before = reads
  const twice = [props.a, props.a]
  return <Said name="read" of={{ before, twice }} />
}
/** Taken apart where it is read: it follows. Taken apart at the start: it stays, as with any getter. */
function Late(props: Props) {
  const { a: first } = props
  const late = () => {
    const { a, ...rest } = props
    return { a, rest }
  }
  return <Said name="late" of={{ first, ...late() }} />
}
const boom = (): string => {
  throw new Error('no such thing')
}
/** It throws who reads it, each time, and nobody else. */
function Throws(props: Props) {
  const tried = [0, 1].map(() => {
    try {
      return props.a
    } catch (e) {
      return (e as Error).message
    }
  })
  return <Said name="throws" of={[...tried, props.b]} />
}
const Falls = (props: Props) => <Text>{String(props.a)}</Text>

const Values = (props: Props & { name: string }) => <Said name={props.name} of={[props.a, props.b]} />
function Merged(props: Props) {
  const all = mergeProps({ a: 'default', b: 'default', c: 'default' }, props)
  const [mine, rest] = splitProps(all, ['a'])
  return <Said name="merged" of={{ a: mine.a, b: rest.b, c: rest.c, get: get(all, 'a') }} />
}
/** Told each time it changes, once. */
function Follows(props: Props) {
  const [told, tell] = createSignal<unknown[]>([])
  createEffect(() => {
    const a = props.a
    tell((all) => [...all, a])
  })
  return <Said name="follows" of={told()} />
}
class Counter {
  name = 'counter'
  view() {
    return <Values name="this" a={[1].map(() => this.name)} b={((...of: number[]) => of.length)(1, 2)} />
  }
}

function Root() {
  const [n, more] = createSignal(0)
  const spread: Props = { a: 'spread', b: 'spread' }
  const live: Props = {
    get a() {
      return `live ${n()}`
    },
  }
  return (
    <Column testTag="page">
      <Shape a={n()} b="plain" c={n() + 1} data-d={n()} />
      <Read a={counted()} />
      <Late a={n()} b={1} c={n() * 2} />
      <Throws a={n() < 9 && boom()} b={n()} />
      <ErrorBoundary fallback={(e: Error) => <Text testTag="fell">{e.message}</Text>}>
        <Falls a={n() < 9 && boom()} />
      </ErrorBoundary>
      <Values name="spread-first" {...spread} a={`getter ${n()}`} />
      <Values name="spread-last" a={`getter ${n()}`} {...spread} />
      <Values name="spread-between" a={`getter ${n()}`} {...spread} b={`getter ${n()}`} />
      <Values name="spread-live" a={`getter ${n()}`} b={n()} {...live} />
      <Merged a={`getter ${n()}`} b="plain" />
      <Follows a={n()} />
      {new Counter().view()}
      <Show when={n() > 0} fallback={<Text testTag="shown">not yet</Text>}>
        <Text testTag="shown">{`shown ${n()}`}</Text>
      </Show>
      <Button testTag="more" text="More" onPress={() => more((x) => x + 1)} />
    </Column>
  )
}

defineApp({ pages: { root: Root } })
