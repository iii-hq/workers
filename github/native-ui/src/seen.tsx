/**
 * What is approved or merged is what the person had in front of them: the
 * pull request and the commit from when its page, card or sheet was shown,
 * never what a reading put there since. When somebody pushes the answers wait:
 * the page says what came, and goes on once the person saw it.
 */

import {
  type Accessor,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  Row,
  Show,
  StatusPanel,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import type { Files, Card as GitHubCard, Item, Pending, Person, Ref, Told } from './model/api'
import { count, isMe, nameOf, same } from './model/say'
import { itemSlot, type Reading, useSlot } from './store'
import { Act } from './ui'

export interface Seen {
  /** The commit in front of the person. */
  sha: Accessor<string>
  /** GitHub has a newer one. */
  moved: Accessor<boolean>
  /** The newest commit, as far as was read. */
  newest: Accessor<string>
  /** The person saw what came. */
  look: () => void
}

/** `head`: the newest commit, as far as was read; `from`: the one the person comes from. */
export function useSeen(head: Accessor<string>, from = ''): Seen {
  const first = createMemo<string>((was) => was || head(), from)
  const [later, setLater] = createSignal('')
  const sha = () => later() || first()
  return { sha, newest: head, moved: () => !!head() && head() !== sha(), look: () => setLater(head()) }
}
export const headOf = (of: Reading<Item>): string => of.value()?.card.pr?.head ?? ''

type Answer = Pick<Reading<Told>, 'value' | 'order'>
/**
 * The one that says how it is now: GitHub was read for it last. The one asked
 * for last is not always that one, for the worker lends what it has when
 * GitHub gives nothing new.
 */
function newerOf(a: Answer, b: Answer): Answer {
  const [x, y] = [a.value(), b.value()]
  if (!x || !y) return x ? a : b
  return ((x.readAt ?? 0) - (y.readAt ?? 0) || a.order() - b.order()) > 0 ? a : b
}

/** Of a pull request two things are read: when they are not of the same commit, the older one is read again. */
export function useSame(files: Reading<Files>, item: Reading<Item>): void {
  const apart = createMemo(() => {
    const [a, b] = [files.value()?.head, headOf(item)]
    return a && b && a !== b ? `${a} ${b}` : ''
  })
  createEffect(() => {
    if (apart()) untrack(() => void (newerOf(files, item) === item ? files : item).load(true))
  })
}

/** Over the answers, when somebody pushed: what is new, and the word that it was seen. */
export function Moved(props: { seen: Seen; item: Item | null }) {
  const all = () => (props.item?.talk ?? []).flatMap((e) => e.commits)
  const since = () => {
    const at = all().findIndex((c) => props.seen.sha().startsWith(c.sha))
    return at < 0 ? [] : all().slice(at + 1)
  }
  return (
    <Show when={props.seen.moved()}>
      <Card testTag="moved" tone="warning" gap={6} padding={[8, 8, 10, 12]}>
        <Row gap={10} align="center">
          <Icon name="git-commit-horizontal" size={16} tone="warning" />
          <Text role="strong" weight={1} maxLines={2}>
            {since().length
              ? `${count(since().length, 'new commit')} since you looked`
              : 'Somebody pushed since you looked'}
          </Text>
          <Act testTag="seen-it" about={props.seen.newest()} kind="outline" small onPress={props.seen.look}>
            {since().length === 1 ? 'I saw it' : 'I saw them'}
          </Act>
        </Row>
        <For each={(since().length ? since() : all()).slice(-3)}>
          {(c) => (
            <Row gap={8}>
              <Text role="codeSmall" tone="muted">
                {c.sha.slice(0, 7)}
              </Text>
              <Text role="small" maxLines={1} weight={1}>
                {c.headline}
              </Text>
            </Row>
          )}
        </For>
      </Card>
    </Show>
  )
}

/** A card of the list as it is now: itself while its repository could not be read, nothing once it left. */
export function stillIn<T extends Ref>(p: Pending | null, c: T): T | GitHubCard | undefined {
  const r = p?.repos.find((r) => same(r.repo, c.repo))
  return !r || r.problem ? c : r.items.find((x) => x.number === c.number)
}

/**
 * The one a person is at, taken out of a list. It stays, with what it waited
 * for when it came, until the person moves on: what the list says of it
 * since is in `card`, and `gone` once it waits no more, whichever of the two
 * readings says so first. `deep`: all of it is
 * needed; `busy`: the person is answering it right now.
 */
export function useFront(
  props: { card: GitHubCard },
  now: () => GitHubCard | undefined,
  list: Reading<Told>,
  deep = () => false,
  busy = () => false,
) {
  const it = props.card
  const known = () => itemSlot(it)
  /** Itself, when it was read after the list. */
  const newer = () => (newerOf(known(), list) === known() ? known().value()?.card : undefined)
  const head = () => (newer() ?? now() ?? it).pr?.head ?? ''
  const seen = useSeen(head, it.pr?.head)
  const item = useSlot(() => (deep() || !now() || seen.moved() ? itemSlot(it) : null))
  const card = createMemo<GitHubCard>(() => ({ ...(now() ?? it), waits: it.waits }))
  const ended = () => (newer()?.state ?? 'OPEN') !== 'OPEN'
  const gone = () => !busy() && (ended() || (!now() && (item.value() ? !item.value()?.card.waits : !!item.error())))
  return { card, seen, item, gone }
}

/** It left the list under the person's eyes: who ended it, as far as GitHub says, and the way on. */
export function Gone(props: { item: Item | null; me: Person; next?: () => void }) {
  const say = () => {
    const i = props.item
    if (!i) return 'This one is not there any more'
    if (i.card.state === 'OPEN') return 'This one no longer waits for you'
    const by = i.pull?.mergedBy ?? i.talk.filter((e) => e.kind === 'closed').pop()?.who
    return `This one is done${by ? `, by ${isMe(by, props.me) ? 'you' : nameOf(by)}` : ''}`
  }
  return (
    <Column>
      <StatusPanel
        testTag="gone"
        variant="info"
        icon="circle-check"
        headline={say()}
        action={
          <Button testTag="gone-next" kind="outline" small visible={!!props.next} onPress={() => props.next?.()}>
            Next
          </Button>
        }
      />
    </Column>
  )
}
