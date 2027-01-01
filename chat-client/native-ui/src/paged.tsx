/** Lists that the worker gives page after page: a first page, and "Show more" while there is more. */
import {
  type Accessor,
  Button,
  batch,
  Column,
  createEffect,
  createSignal,
  EmptyState,
  type JSX,
  on,
  onCleanup,
  Row,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { act, call, say } from './api'

export interface Paged<T, A> {
  /** Null until the first page was read, and once nothing is asked. */
  items: Accessor<readonly T[] | null>
  /** The answer with the first page: its counts, and what else it says. */
  first: Accessor<A | null>
  /** Something else was asked than what is shown. */
  waits: Accessor<boolean>
  hasMore: Accessor<boolean>
  error: Accessor<string | null>
  /** Reads the ones after the last. */
  more: () => Promise<void>
  /** Reads from the beginning, as much as is shown. */
  again: () => Promise<void>
}

const MOST = 100

/** What is shown stays until the next answer is there. `payload` asks for something else when it changes. */
export function paged<T, A extends { next: string | number | null }>(
  name: string,
  payload: () => Record<string, unknown> | null,
  of: (answer: A) => readonly T[],
  size: number,
): Paged<T, A> {
  const [items, setItems] = createSignal<readonly T[] | null>(null)
  const [first, setFirst] = createSignal<A | null>(null)
  const [next, setNext] = createSignal<string | number | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [waits, setWaits] = createSignal(false)
  let turn = 0
  let shown = ''
  const asked = () => {
    const now = payload()
    return now ? JSON.stringify(now) : ''
  }
  const read = async (key: string) => {
    const mine = ++turn
    if (!key) {
      shown = ''
      batch(() => {
        setItems(null)
        setFirst(null)
        setNext(null)
        setError(null)
        setWaits(false)
      })
      return
    }
    const limit = shown === key ? Math.min(MOST, Math.max(size, items()?.length ?? 0)) : size
    setWaits(shown !== key)
    try {
      const answer = await call<A>(name, { ...JSON.parse(key), limit })
      if (mine !== turn) return
      shown = key
      batch(() => {
        setFirst(() => answer)
        setItems(() => of(answer))
        setNext(() => answer.next)
        setError(null)
        setWaits(false)
      })
    } catch (e) {
      if (mine !== turn) return
      batch(() => {
        if (shown !== key) setItems(null)
        setError(say(e))
        setWaits(false)
      })
    }
  }
  createEffect(on(asked, (key) => void read(key)))
  onCleanup(() => {
    turn += 1
  })
  const more = async () => {
    const before = next()
    const mine = turn
    if (before === null || !shown) return
    await act(async () => {
      const page = await call<A>(name, { ...JSON.parse(shown), limit: size, before })
      if (mine !== turn) return
      batch(() => {
        setItems((all) => [...(all ?? []), ...of(page)])
        setNext(() => page.next)
      })
    })
  }
  return { items, first, waits, hasMore: () => next() !== null, error, more, again: () => read(asked()) }
}

/** Under the rows: more of them, or that something else is on its way. */
export function More(props: { of: Paged<unknown, unknown>; children?: JSX.Element }) {
  const [asking, setAsking] = createSignal(false)
  const more = async () => {
    setAsking(true)
    await props.of.more()
    setAsking(false)
  }
  const some = () => (props.of.items()?.length ?? 0) > 0
  return (
    <Column visible={some()} gap={8} padding={[8, 12, 16, 12]}>
      <Show when={props.of.hasMore() && !props.of.waits()}>
        <Row>
          <Button testTag="show-more" small loading={asking()} onPress={() => void more()}>
            Show more
          </Button>
        </Row>
      </Show>
      <Spinner visible={props.of.waits()} padding={12} />
      <Show when={some() && props.of.error() !== null}>
        <Row gap={8} align="center">
          <Text role="small" tone="danger" weight={1} text={props.of.error() ?? ''} />
          <Button testTag="again" small onPress={() => void props.of.again()}>
            Try again
          </Button>
        </Row>
      </Show>
      {props.children}
    </Column>
  )
}

/** In place of the rows, while there are none: it is read, it could not be, or there is nothing. */
export const NoRows = (props: { of: Paged<unknown, unknown>; children: JSX.Element }) => (
  <Show
    when={props.of.error() === null}
    fallback={
      <EmptyState
        testTag="not-read"
        icon="circle-alert"
        title="This could not be read"
        description={props.of.error() ?? ''}
        actions={
          <Button testTag="again" onPress={() => void props.of.again()}>
            Try again
          </Button>
        }
      />
    }
  >
    <Show when={props.of.items() !== null && !props.of.waits()} fallback={<Spinner padding={32} />}>
      {props.children}
    </Show>
  </Show>
)
