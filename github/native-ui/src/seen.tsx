/**
 * What is approved or merged is what the person had in front of them: the
 * pull request, its commit and the branch it goes into, from when its page,
 * card or sheet was shown, never what a reading put there since. When
 * somebody pushes the answers wait: the page says what came, and goes on once
 * the person saw it. They wait as well until all that the page shows of the
 * commit is of that one, and was read.
 */

import {
  type Accessor,
  Button,
  Card,
  Column,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  onCleanup,
  Row,
  Show,
  StatusPanel,
  Text,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import type { Card as GitHubCard, Item, Pending, Person, Ref, Told } from './model/api'
import { count, isMe, nameOf, same } from './model/say'
import { itemSlot, type Reading, useSlot } from './store'
import { Act } from './ui'

type Answer = Pick<Reading<Told>, 'value' | 'order'>
/** Something read that is of a commit. */
interface Part {
  of: Reading<Told>
  head: Accessor<string>
  /** What it is, in words. */
  what: string
}

export interface Seen {
  /** The commit in front of the person, and the branch it goes into ('' until that was read). */
  sha: Accessor<string>
  base: Accessor<string>
  /** Both, for a button that decides about them. */
  about: Accessor<string>
  /** The newest commit, as far as was read. */
  newest: Accessor<string>
  /** GitHub has a newer one, or it goes into another branch now. */
  moved: Accessor<boolean>
  /** What decides is on: the person saw it, and all that is on screen is of it. */
  ready: Accessor<boolean>
  /** What is on screen and not of it. */
  missing: Accessor<Part | undefined>
  item: Reading<Item>
  /** The person saw what came. It has to be on screen: Moved asks for this only then. */
  look: () => void
  /** While the caller is on screen, so is this. */
  shows: (part: Part) => void
}
/** In a page, a card or a sheet with answers: what of the commit is in front of the person. */
export const InFront = createContext<Seen | null>(null)

/**
 * The one that says how it is now: GitHub was read for it last. The one asked
 * for last is not always that one, for the worker lends what it has when
 * GitHub gives nothing new.
 */
function newerOf<A extends Answer, B extends Answer>(a: A, b: B): A | B {
  const [x, y] = [a.value(), b.value()]
  if (!x || !y) return x ? a : b
  return ((x.readAt ?? 0) - (y.readAt ?? 0) || a.order() - b.order()) > 0 ? a : b
}
export const headOf = (of: Reading<Item>): string => of.value()?.card.pr?.head ?? ''

/**
 * `list`: what else names the newest commit; `from`: the one the person comes
 * from; `whole`: the pull request itself is on screen, with its checks.
 */
export function useSeen(item: Reading<Item>, over: { list?: Part; from?: string; whole?: () => boolean } = {}): Seen {
  const own: Part = { of: item, head: () => headOf(item), what: 'pull request' }
  const [shown, setShown] = createSignal<readonly Part[]>([])
  const parts = () => [...(over.list ? [over.list] : []), own, ...shown()]
  const newest = createMemo(() => {
    const [one, ...rest] = parts().filter((p) => p.head())
    return one ? rest.reduce((a, b) => (newerOf(a.of, b.of) === a.of ? a : b), one).head() : ''
  })
  // The branch, and the reading that brought it: what was read before that is of the one before, also when the
  // worker lends it again because GitHub gives nothing new.
  const base = createMemo<{ name: string; order: number; at: number }>(
    (was) => {
      const now = item.value()
      const name = now?.pull?.base ?? ''
      if (!name || name === was.name) return was
      return was.name ? { name, order: item.order(), at: now?.readAt ?? 0 } : { name, order: 0, at: 0 }
    },
    { name: '', order: 0, at: 0 },
  )
  const began = createMemo<string[]>((was) => [was[0] || newest(), was[1] || base().name], [over.from ?? '', ''])
  const [later, setLater] = createSignal<string[] | null>(null)
  const at = () => later() ?? began()
  const sha = () => at()[0]
  const into = () => at()[1] || base().name
  const moved = () => (!!newest() && newest() !== sha()) || base().name !== into()
  const old = (p: Part, head: string) =>
    p.head() !== head || (p !== own && (p.of.order() < base().order || (p.of.value()?.readAt ?? base().at) < base().at))
  /** The list, while it is the one this device kept: it says nothing that a decision can stand on. */
  const lent = () => (!over.whole?.() && over.list?.of.value()?.kept ? over.list : undefined)
  const missing = createMemo(() => [...(over.whole?.() ? [own] : []), ...shown()].find((p) => old(p, sha())) ?? lent())
  // What is of another commit than the newest one is read again, each time that comes about.
  const asked = new Set<string>()
  createEffect(() => {
    for (const p of [own, ...shown()]) {
      const key = `${p.what} ${p.head()} ${newest()} ${base().order}`
      if (!p.of.value() || !newest() || !old(p, newest()) || asked.has(key)) continue
      asked.add(key)
      untrack(() => void p.of.load(true))
    }
  })
  return {
    sha,
    base: into,
    about: () => [...at(), !missing()].join(' '),
    newest,
    moved,
    missing,
    ready: () => !!sha() && !moved() && !missing(),
    item,
    look: () => void setLater([newest(), base().name]),
    shows: (part) => {
      setShown((all) => [...all, part])
      onCleanup(() => setShown((all) => all.filter((p) => p !== part)))
    },
  }
}

/** Says to the page that this is on screen, of the commit in `head`. */
export function useShown(of: Reading<Told & { head: string }>, what: string): Seen | null {
  const seen = useContext(InFront)
  seen?.shows({ of, head: () => of.value()?.head ?? '', what })
  return seen
}

/** Over the answers, while they wait: what came since and the word that it was seen, or what is not read yet. */
export function Moved(props: { seen: Seen }) {
  const seen = props.seen
  const here = () => headOf(seen.item) === seen.newest()
  const all = () => (here() ? (seen.item.value()?.talk ?? []) : []).flatMap((e) => e.commits)
  const pushed = () => seen.newest() !== seen.sha()
  const since = () => {
    const at = all().findIndex((c) => seen.sha().startsWith(c.sha))
    return at < 0 ? [] : all().slice(at + 1)
  }
  const turned = () => {
    const now = seen.item.value()?.pull?.base
    return !!now && now !== seen.base() ? now : ''
  }
  /** What is still to come, or could not be read. */
  const Missing = (p: { of: Reading<Told>; what: string; first: string }) => {
    const failed = () => p.of.error() ?? p.of.value()?.late
    return (
      <Row gap={10} align="center" testTag="missing">
        <Text role="small" tone={p.of.busy() ? 'muted' : 'warning'} weight={1}>
          {p.of.busy()
            ? p.first
            : failed()
              ? `The ${p.what} couldn’t be read.`
              : 'GitHub still answers with the version before.'}
        </Text>
        <Button testTag="read-again" kind="outline" small visible={!p.of.busy()} onPress={() => void p.of.load(true)}>
          Try again
        </Button>
      </Row>
    )
  }
  return (
    <Show
      when={seen.moved()}
      fallback={
        // What was never read has its own sign where it goes.
        <Show when={(seen.missing()?.of.value() || seen.missing()?.of.error()) && seen.missing()}>
          {(p: Accessor<Part>) => <Missing of={p().of} what={p().what} first="Reading the new version" />}
        </Show>
      }
    >
      <Card testTag="moved" tone="warning" gap={6} padding={[8, 8, 10, 12]}>
        <Row gap={10} align="center">
          <Icon name={pushed() ? 'git-commit-horizontal' : 'git-branch'} size={16} tone="warning" />
          <Text role="strong" weight={1} maxLines={2}>
            {since().length
              ? `${count(since().length, 'new commit')} since you looked`
              : pushed()
                ? 'Somebody pushed since you looked'
                : `Now into ${turned()}`}
          </Text>
          <Act
            testTag="seen-it"
            about={`${seen.newest()} ${turned()}`}
            kind="outline"
            small
            enabled={here()}
            onPress={seen.look}
          >
            {since().length < 2 && (since().length || turned()) ? 'I saw it' : 'I saw them'}
          </Act>
        </Row>
        <Show when={pushed()}>
          <Text role="small" visible={!!turned()}>
            {`Now into ${turned()}`}
          </Text>
          <Show when={here()} fallback={<Missing of={seen.item} what="new commits" first="Reading the new commits" />}>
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
          </Show>
        </Show>
      </Card>
    </Show>
  )
}

/** A card of the list as it is now: itself while its repository could not be read, nothing once it left. */
export function stillIn<T extends Ref>(p: Pending | null, c: T): T | GitHubCard | undefined {
  const r = p?.repos.find((r) => same(r.repo, c.repo))
  return !r || r.problem ? c : r.items.find((x) => x.number === c.number)
}

/** The list was read with it: that it is there is no longer only this device's word. */
export const isRead = (p: Pending, c: Ref): boolean =>
  !p.kept && !!p.repos.find((r) => same(r.repo, c.repo))?.items.some((x) => x.number === c.number)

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
  const known = itemSlot(it)
  /** Itself, when it was read after the list. */
  const newer = () => (newerOf(known, list) === known ? known.value()?.card : undefined)
  const seen = useSeen(known, {
    list: { of: list, head: () => now()?.pr?.head ?? '', what: 'list' },
    from: it.pr?.head,
    whole: deep,
  })
  // The list doesn't say which branch it goes into.
  useSlot(() => (it.pr ? known : null))
  createEffect(() => void (now() || untrack(() => known.load())))
  const item = useSlot(() => (deep() || !now() || seen.moved() ? known : null))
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
