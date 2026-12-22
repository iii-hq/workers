/**
 * What GitHub puts on Home. They read what the pages read (one VM, one
 * store): a Home with all of them asks the worker once.
 */

import {
  type Accessor,
  Avatar,
  Button,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  defineWidget,
  For,
  Image,
  iii,
  type JSX,
  List,
  ListRow,
  Meter,
  onCleanup,
  param,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
  type Tone,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { approve, open, runAgain, whole } from './actions'
import type {
  Artifact,
  ArtifactCard,
  Card,
  Milestone,
  Overview,
  Pending,
  Person,
  Problem,
  Ref,
  Told,
} from './model/api'
import { keyOf } from './model/api'
import { count, dueText, failureText, listed, opinionText, shortRepo, unread, why } from './model/say'
import { blocks, type Frame, fileOf, frames } from './model/text'
import { leave, useQueue } from './pages/next'
import { nextOut } from './pages/repo'
import { againState } from './pages/repos'
import { artifactSlot, artifactsSlot, itemSlot, overviewSlot, type Reading, reruns, usePending, useSlot } from './store'
import { nothingWaits, oldness, Who } from './ui'

/** The widget's view once there is something to draw; before that, why not. When it is not new, since when. */
function Ready<T extends Told>(props: { of: Reading<T>; children: (v: Accessor<T>) => JSX.Element }) {
  const why = () => {
    const e = props.of.error()
    return e ? failureText(e.code, e.message).title : ''
  }
  return (
    <Show
      when={props.of.value()}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={why()} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={3}>
              {why()}
            </Text>
          </Show>
        </Column>
      }
    >
      {(v: Accessor<NonNullable<T>>) => (
        <>
          {props.children(v as Accessor<T>)}
          <Show when={oldness(props.of)}>
            {(p: Accessor<Problem>) => (
              <Row testTag="widget-late" gap={6} align="center">
                <Text role="small" tone="warning" maxLines={1} weight={1}>
                  {failureText(p().code, p().message).title}
                </Text>
                <Timestamp at={v().readAt} style="time" role="small" tone="muted" />
              </Row>
            )}
          </Show>
        </>
      )}
    </Show>
  )
}

// ── For you ─────────────────────────────────────────────────────────────────

export const waiting = defineWidget({
  title: 'For you',
  icon: 'git-pull-request',
  blurb: 'How many issues and pull requests wait for you, by repository',
  sizes: ['S'],
  size: 'S',
  view: WaitingView,
})

function WaitingView() {
  const pending = usePending()
  const busy = (p: Pending) => p.repos.filter((r) => r.items.length)
  const n = (p: Pending) => busy(p).reduce((sum, r) => sum + r.items.length, 0)
  return (
    <Widget testTag="waiting" title="For you" open="root">
      <Ready of={pending}>
        {(p) => (
          <Column weight={1} justify="spaceBetween">
            <Text testTag="waiting-count" role="display" size={48}>
              {n(p()) || (nothingWaits(pending).sure ? 'Nothing' : 'None seen')}
            </Text>
            <Column gap={8}>
              <Meter
                visible={n(p()) > 0}
                values={busy(p())
                  .slice(0, 6)
                  .map((r) => r.items.length)}
                labels={busy(p())
                  .slice(0, 6)
                  .map((r) => r.repo)}
                thickness={8}
              />
              <Text testTag="waiting-under" role="small" tone="muted" maxLines={2}>
                {n(p())
                  ? `in ${count(busy(p()).length, 'repository', 'repositories')}${p().leftOut ? `, ${p().leftOut} not looked at` : ''}`
                  : nothingWaits(pending).sure
                    ? 'waits for you'
                    : nothingWaits(pending).detail}
              </Text>
            </Column>
          </Column>
        )}
      </Ready>
    </Widget>
  )
}

// ── A check that stops you ──────────────────────────────────────────────────

export const stopped = defineWidget({
  title: 'Stopped by a check',
  icon: 'circle-alert',
  blurb: 'The first of your pull requests with a failed check, and a way to run it again',
  sizes: ['S', 'M'],
  size: 'S',
  view: StoppedView,
})

function StoppedView() {
  const pending = usePending()
  const all = createMemo(() => (pending.value()?.repos ?? []).flatMap((r) => r.items))
  const broken = () => all().find((c) => c.waits?.reason === 'checks' && c.pr?.checks.broken.length)
  const asked = () => reruns()[reruns().length - 1]
  const which = (): Ref | null => asked() ?? broken() ?? null
  const item = useSlot(() => (asked() ? itemSlot(asked()) : null))
  const state = () => (asked() ? againState(asked(), item) : null)
  const check = () => broken()?.pr?.checks.broken[0]
  return (
    <Widget
      testTag="stopped"
      title={which() ? `#${which()?.number}` : 'Checks'}
      tone={broken() && !asked() ? 'danger' : 'default'}
      open={which() ? 'item' : 'root'}
      openParams={
        which() ? { repo: which()?.repo as string, number: which()?.number as number, tab: 'checks' } : undefined
      }
    >
      <Ready of={pending}>
        {(p) => (
          <Column weight={1} justify="spaceBetween" gap={8}>
            <Column gap={2}>
              <Text testTag="stopped-what" role="strong" maxLines={2}>
                {asked()
                  ? `${asked().name} ${{ running: 'runs again', passed: 'passed', failed: 'failed again', silent: 'shows no new run' }[state() ?? 'running']}`
                  : check()
                    ? `${check()?.name} failed`
                    : nothingWaits(pending).sure
                      ? 'Nothing is stopped'
                      : 'None seen stopped'}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {broken()
                  ? opinionText(broken() as Card, p().viewer).replace(/\.$/, '') || (broken()?.repo as string)
                  : asked()
                    ? whole(asked())
                    : nothingWaits(pending).sure
                      ? 'No check failed on yours'
                      : unread(p()) || 'Not all of it could be read'}
              </Text>
            </Column>
            <Show
              when={asked()}
              fallback={
                <Button
                  testTag="widget-again"
                  kind="outline"
                  small
                  icon="rotate-ccw"
                  width={-1}
                  visible={!!check()?.run}
                  onPress={() => {
                    const [c, b] = [broken(), check()]
                    if (c && b?.run) void runAgain(c, b.run, b.name)
                  }}
                >
                  Run again
                </Button>
              }
            >
              <Timestamp
                at={asked()?.at ?? null}
                style="elapsed"
                role="codeSmall"
                tone="muted"
                visible={state() === 'running'}
              />
            </Show>
          </Column>
        )}
      </Ready>
    </Widget>
  )
}

// ── Next for you ────────────────────────────────────────────────────────────

export const next = defineWidget({
  title: 'Next for you',
  icon: 'git-pull-request',
  blurb: 'What frees the most when you answer it, one at a time',
  sizes: ['M', 'L'],
  size: 'M',
  view: NextView,
})

const VERB: Record<string, string> = {
  ready: 'Merge',
  checks: 'See why',
  conflicts: 'Open',
  reply: 'Answer',
  changes: 'Open',
  review: 'Read it',
  assigned: 'Open',
}

function NextView() {
  const w = useWidget<typeof next>()
  const { pending, all, me } = useQueue()
  const now = () => all()[0]
  return (
    <Widget testTag="next-widget" badge={all().length ? `${all().length} left` : undefined} open="next">
      <Ready of={pending}>
        {() => (
          <Show
            when={now()}
            fallback={
              <Column weight={1} justify="center">
                <Text role="title">{nothingWaits(pending).title}</Text>
                <Text role="small" tone="muted" maxLines={3}>
                  {nothingWaits(pending).detail}
                </Text>
              </Column>
            }
          >
            {(c: Accessor<Card>) => (
              <Column weight={1} justify="spaceBetween" gap={8}>
                <Row gap={12} align="start">
                  <Who who={c().author} size={28} />
                  <Column weight={1} gap={2}>
                    <Text testTag="next-title" role="strong" maxLines={w.size() === 'M' ? 1 : 2}>
                      {c().title}
                    </Text>
                    <Text
                      role="small"
                      tone={why(c(), me()).tone === 'default' ? 'muted' : why(c(), me()).tone}
                      maxLines={1}
                    >
                      {`${c().repo}, ${why(c(), me()).text}`}
                    </Text>
                  </Column>
                </Row>
                <Show when={w.size() === 'L'}>
                  <Column gap={8}>
                    <For each={all().slice(1, 5)}>
                      {(r) => (
                        <Row gap={8}>
                          <Text role="codeSmall" tone="faint">{`#${r.number}`}</Text>
                          <Text role="small" tone="muted" maxLines={1} weight={1}>
                            {r.title}
                          </Text>
                        </Row>
                      )}
                    </For>
                  </Column>
                </Show>
                <Row gap={8}>
                  <Button
                    testTag="next-do"
                    kind="primary"
                    small
                    onPress={() => void iii.nav.push('next', { key: keyOf(c()) })}
                  >
                    {VERB[c().waits?.reason ?? 'assigned']}
                  </Button>
                  <Button
                    testTag="next-later"
                    kind="outline"
                    small
                    visible={all().length > 1}
                    onPress={() => leave(keyOf(c()))}
                  >
                    Later
                  </Button>
                </Row>
              </Column>
            )}
          </Show>
        )}
      </Ready>
    </Widget>
  )
}

// ── What was built last ─────────────────────────────────────────────────────

export const built = defineWidget({
  title: 'New artifact',
  icon: 'image',
  blurb: 'The pictures of the last thing an agent built for you, before and after',
  sizes: ['M', 'L'],
  size: 'M',
  view: BuiltView,
})

/** The newest artifact of the first pull requests that wait: one reading for each. */
function useNewest(pending: Reading<Pending>) {
  const all = createMemo(() => (pending.value()?.repos ?? []).flatMap((r) => r.items).filter((c) => c.kind === 'pr'))
  const from = createMemo(() => [...all()].sort((a, b) => Number(b.author.bot) - Number(a.author.bot)).slice(0, 3))
  const readings = [0, 1, 2].map((i) => useSlot(() => (from()[i] ? artifactsSlot(from()[i]) : null)))
  const newest = createMemo(() => {
    let best: { card: Card; artifact: ArtifactCard } | null = null
    from().forEach((card, i) => {
      for (const artifact of readings[i].value()?.artifacts ?? []) {
        // With pictures first: this is a widget to look at.
        const better =
          !best ||
          Number(artifact.media.length > 0) > Number(best.artifact.media.length > 0) ||
          (artifact.media.length > 0 === best.artifact.media.length > 0 &&
            (artifact.updated ?? 0) > (best.artifact.updated ?? 0))
        if (better) best = { card, artifact }
      }
    })
    return best as { card: Card; artifact: ArtifactCard } | null
  })
  /** Why there is none to show, as far as was looked. */
  const none = (): string => {
    const seen = from().map((_, i) => readings[i])
    const failed = seen.find((r) => !r.value())?.error()
    if (failed) return `The artifacts could not be read: ${failureText(failed.code, failed.message).title}`
    if (seen.length && seen.every((r) => !r.value()?.available)) return 'GitHub doesn’t serve artifacts here'
    if (!seen.length) return nothingWaits(pending).sure ? 'No pull request waits for you' : nothingWaits(pending).title
    return all().length > seen.length
      ? `No artifacts on the ${seen.length} looked at`
      : 'No artifacts on what waits for you'
  }
  return { newest, none, busy: () => from().some((_, i) => !readings[i].value() && !readings[i].error()) }
}

const Shot = (props: { at: Ref; url: string; name: string; width?: number }) => (
  <Image
    file={fileOf(props.at.repo, props.at.number, props.url)}
    a11yLabel={props.name || 'Picture'}
    fit="cover"
    anchor="top"
    radius={8}
    height={-1}
    width={props.width ?? -1}
    weight={props.width ? 0 : 1}
  />
)

function BuiltView() {
  const w = useWidget<typeof built>()
  const pending = usePending()
  const { newest, none, busy } = useNewest(pending)
  const large = () => w.size() === 'L'
  // Before and after are in its text, which the list does not have.
  const whole = useSlot<Artifact>(() =>
    large() && newest() ? artifactSlot(newest()?.card as Card, newest()?.artifact.number as number, null) : null,
  )
  const pair = createMemo<Frame | null>(() => frames(blocks(whole.value()?.body ?? '')).find((f) => f.before) ?? null)
  const pictures = () => newest()?.artifact.media.filter((m) => m.kind === 'picture') ?? []
  const made = (a: ArtifactCard) =>
    a.kind === 'html'
      ? 'a report'
      : listed(
          [a.pictures ? count(a.pictures, 'picture') : '', a.videos ? count(a.videos, 'video') : ''].filter(Boolean),
        ) || 'a text'
  return (
    <Widget
      testTag="built"
      title={large() && newest() ? newest()?.artifact.name : 'New artifact'}
      badge={newest() ? `#${newest()?.card.number}` : undefined}
      open={newest() ? 'artifact' : 'root'}
      openParams={
        newest()
          ? {
              repo: newest()?.card.repo as string,
              number: newest()?.card.number as number,
              artifact: newest()?.artifact.number as number,
            }
          : undefined
      }
    >
      <Ready of={pending}>
        {(p) => (
          <Show
            when={newest()}
            fallback={
              <Column weight={1} justify="center" align="center">
                <Show
                  when={busy()}
                  fallback={
                    <Text testTag="built-none" tone="muted" align="center">
                      {none()}
                    </Text>
                  }
                >
                  <Spinner />
                </Show>
              </Column>
            }
          >
            {(n: Accessor<{ card: Card; artifact: ArtifactCard }>) => (
              <Show
                when={large()}
                fallback={
                  <Row weight={1} gap={12} align="stretch">
                    <For each={pictures().slice(0, (w.box().w ?? 0) > 300 ? 2 : 1)}>
                      {(m) => <Shot at={n().card} url={m.url} name={m.alt} width={64} />}
                    </For>
                    <Column weight={1} justify="spaceBetween">
                      <Text role="strong" maxLines={2}>
                        {n().artifact.name}
                      </Text>
                      <Row gap={4} wrap>
                        <Text role="small" tone="muted" maxLines={1}>
                          {made(n().artifact)}
                        </Text>
                        <Timestamp at={n().artifact.updated} style="relative" role="small" tone="faint" />
                      </Row>
                    </Column>
                  </Row>
                }
              >
                <Column weight={1} gap={10}>
                  <Row weight={1} gap={12} align="stretch">
                    <Show
                      when={pair()}
                      fallback={
                        <For each={pictures().slice(0, 2)}>
                          {(m) => <Shot at={n().card} url={m.url} name={m.alt} />}
                        </For>
                      }
                    >
                      {(f: Accessor<Frame>) => (
                        <>
                          <Labelled name="Before">
                            <Shot at={n().card} url={f().before?.url ?? ''} name="Before" />
                          </Labelled>
                          <Labelled name="After">
                            <Shot at={n().card} url={f().url} name="After" />
                          </Labelled>
                        </>
                      )}
                    </Show>
                  </Row>
                  <Row gap={8}>
                    <Yes
                      card={n().card}
                      visible={
                        n().card.waits?.reason === 'review' ||
                        !n().card.pr?.opinions.some((o) => o.who.login === p().viewer.login)
                      }
                    />
                    <Button testTag="built-open" weight={1} small kind="outline" onPress={() => open(n().card)}>
                      Pull request
                    </Button>
                  </Row>
                </Column>
              </Show>
            )}
          </Show>
        )}
      </Ready>
    </Widget>
  )
}
const Labelled = (props: { name: string; children: JSX.Element }) => (
  <Column weight={1} gap={6} align="stretch">
    <Column weight={1}>{props.children}</Column>
    <Text role="small" tone="muted" align="center">
      {props.name}
    </Text>
  </Column>
)
/** Home draws no dialog, and a thumb lands there by accident: the first press asks, the second says yes. */
function Yes(props: { card: Card; visible: boolean }) {
  const [asks, setAsks] = createSignal(false)
  createEffect(() => {
    if (!asks()) return
    const t = setTimeout(() => setAsks(false), 5_000)
    onCleanup(() => clearTimeout(t))
  })
  const press = () => {
    if (!asks()) return setAsks(true)
    setAsks(false)
    void approve(props.card, props.card.pr?.head ?? '')
  }
  return (
    <Button testTag="built-approve" weight={1} small kind="primary" visible={props.visible} onPress={press}>
      {asks() ? `Yes, approve #${props.card.number}` : 'Approve'}
    </Button>
  )
}

// ── Repositories ────────────────────────────────────────────────────────────

export const repositories = defineWidget({
  title: 'Repositories',
  icon: 'folder-git-2',
  blurb: 'The repositories you follow, with how much waits in each and why',
  sizes: ['M', 'L', 'XL'],
  size: 'L',
  view: RepositoriesView,
})

interface PlaceRow {
  key: string
  who: string
  why: string
  tone: Tone
  many: string
}

function RepositoriesView() {
  const pending = usePending()
  const rows = createList<PlaceRow>({ key: 'key' })
  createEffect(() => {
    const p = pending.value()
    const { sure } = nothingWaits(pending)
    rows.set(
      (p?.repos ?? []).map((r) => {
        const first = r.items[0]
        const said = first ? why(first, p?.viewer as Person) : null
        const which = first?.pr && said?.tone === 'danger' ? ` on #${first.number}` : ''
        return {
          key: r.repo,
          who: shortRepo(r.repo),
          why: said ? `${said.text}${which}` : sure ? 'quiet' : 'nothing in what was read',
          tone: said?.tone ?? 'default',
          many: r.items.length ? String(r.items.length) : '',
        }
      }),
    )
  })
  return (
    <Widget
      testTag="repositories"
      badge={pending.value() ? `${pending.value()?.repos.length} that you follow` : undefined}
      open="root"
    >
      <Ready of={pending}>
        {() => (
          <List
            weight={1}
            fit
            dividers
            source={rows}
            templates={[
              (row) => (
                <ListRow
                  title={row.key}
                  subtitle={row.why}
                  subtitleTone={row.tone}
                  padding={[8, 0]}
                  leading={<Avatar name={row.who} shape="rounded" size={28} />}
                  trailing={<Text role="heading" text={row.many} />}
                  onPress={(r: PlaceRow) => void iii.nav.push('repo', { repo: r.key })}
                />
              ),
            ]}
          />
        )}
      </Ready>
    </Widget>
  )
}

// ── What goes out next ──────────────────────────────────────────────────────

const ANY = 'any'
export const release = defineWidget({
  title: 'Next release',
  icon: 'milestone',
  blurb: 'How much of a milestone is in, and what holds the rest',
  sizes: ['M', 'L'],
  size: 'M',
  params: { repo: param.from('github::repo::options', { label: 'Repository', default: ANY }) },
  view: ReleaseView,
})

function ReleaseView() {
  const w = useWidget<typeof release>()
  const pending = usePending()
  const picked = () => (w.params().repo === ANY ? null : w.params().repo)
  // Any: the first of theirs that has one. A reading each, so not many.
  const names = createMemo(() =>
    picked() ? [picked() as string] : (pending.value()?.repos ?? []).slice(0, 3).map((r) => r.repo),
  )
  const readings = [0, 1, 2].map((i) => useSlot(() => (names()[i] ? overviewSlot(names()[i], {}) : null)))
  const found = createMemo(() => {
    for (const r of readings) {
      const o = r.value()
      const m = o && nextOut(o.milestones)
      if (o && m) return { o, m }
    }
    return null
  })
  /** Why there is none to show, as far as was looked. */
  const none = (): string => {
    const failed = names().filter((_, i) => !readings[i].value())
    if (failed.length) return `${listed(failed.map(shortRepo))} could not be read`
    return names().length
      ? `No milestone is open in ${listed(names().map(picked() ? String : shortRepo))}`
      : 'No repository to look in'
  }
  const first = (): Reading<Told> => (picked() ? readings[0] : pending)
  const busy = () => names().some((_, i) => !readings[i].value() && !readings[i].error())
  return (
    <Widget
      testTag="release"
      title={found()?.m.title ?? 'Next release'}
      subtitle={found() ? found()?.o.repo : undefined}
      badge={found()?.m.due ? dueText(found()?.m.due as number, found()?.o.readAt ?? null) : undefined}
      open={found() ? 'repo' : 'root'}
      openParams={found() ? { repo: found()?.o.repo as string, milestone: found()?.m.title as string } : undefined}
    >
      <Ready of={first()}>
        {() => (
          <Show
            when={found()}
            fallback={
              <Column weight={1} justify="center" align="center">
                <Show
                  when={busy()}
                  fallback={
                    <Text testTag="release-none" tone="muted" align="center">
                      {none()}
                    </Text>
                  }
                >
                  <Spinner />
                </Show>
              </Column>
            }
          >
            {(f: Accessor<{ o: Overview; m: Milestone }>) => (
              <Holds overview={f().o} milestone={f().m} most={w.size() === 'L' ? 6 : 2} />
            )}
          </Show>
        )}
      </Ready>
    </Widget>
  )
}

function Holds(props: { overview: Overview; milestone: Milestone; most: number }) {
  const m = () => props.milestone
  const left = createMemo(() => {
    const all = [...props.overview.prs, ...props.overview.issues].filter((c) => c.milestone === m().title)
    const worst = (c: Card) => ({ danger: 0, warning: 1 })[why(c, props.overview.viewer).tone as string] ?? 2
    return all.map((c) => ({ c, said: why(c, props.overview.viewer) })).sort((a, b) => worst(a.c) - worst(b.c))
  })
  const stuck = () => left().filter((l) => l.said.tone === 'danger').length
  return (
    <Column weight={1} justify="spaceBetween" gap={6}>
      <Text testTag="release-in" role="title" size={28}>{`${m().closed} of ${m().open + m().closed} in`}</Text>
      <Meter
        values={[m().closed, stuck()]}
        tones={['success', 'danger']}
        labels={['In', 'Stopped']}
        max={m().open + m().closed}
        thickness={8}
      />
      <Column gap={2}>
        <For each={left().slice(0, props.most)}>
          {(l) => (
            <Row gap={8} align="center">
              <Text role="codeSmall" tone="muted">{`#${l.c.number}`}</Text>
              <Text role="small" tone={l.said.tone === 'default' ? 'muted' : l.said.tone} maxLines={1} weight={1}>
                {l.said.text || l.c.title}
              </Text>
            </Row>
          )}
        </For>
      </Column>
    </Column>
  )
}

// ── From the agents ─────────────────────────────────────────────────────────

export const agents = defineWidget({
  title: 'From the agents',
  icon: 'bot',
  blurb: 'The open pull requests your agents made, and how each stands',
  sizes: ['M', 'L'],
  size: 'M',
  view: AgentsView,
})

/** How one stands in two or three words. */
function shortly(c: Card, me: Person): { text: string; tone: Tone } {
  const checks = c.pr?.checks
  const said = why(c, me).tone
  const tone = said === 'default' ? 'muted' : said
  if (checks?.failed) return { text: `${count(checks.failed, 'check')} failed`, tone: 'danger' }
  if (c.pr?.conflicts) return { text: 'conflicts', tone: 'warning' }
  if (checks?.running)
    return { text: `${checks.total - checks.running} of ${count(checks.total, 'check')}`, tone: 'muted' }
  if (c.pr?.draft) return { text: 'draft', tone: 'muted' }
  if (c.waits?.reason === 'review') return { text: 'your review', tone }
  if (c.waits?.reason === 'reply') return { text: 'your answer', tone }
  return c.pr?.ready ? { text: 'can go in', tone } : { text: `#${c.number}`, tone: 'muted' }
}

/** The repositories looked at: a reading each. */
const LOOKED = 4

function AgentsView() {
  const pending = usePending()
  const names = createMemo(() => (pending.value()?.repos ?? []).slice(0, LOOKED).map((r) => r.repo))
  const readings = Array.from({ length: LOOKED }, (_, i) =>
    useSlot(() => (names()[i] ? overviewSlot(names()[i], {}) : null)),
  )
  const all = createMemo(() => {
    const seen = new Map<string, Card>()
    for (const r of pending.value()?.repos ?? [])
      for (const c of r.items) if (c.kind === 'pr' && c.author.bot) seen.set(keyOf(c), c)
    for (const r of readings) for (const c of r.value()?.prs ?? []) if (c.author.bot) seen.set(keyOf(c), c)
    return [...seen.values()]
  })
  // More of them may be open than what was looked at has.
  const every = () =>
    (pending.value()?.repos.length ?? 0) <= LOOKED &&
    names().every((_, i) => (readings[i].value()?.prsTotal ?? 1) <= (readings[i].value()?.prs.length ?? 0))
  const busy = () => names().some((_, i) => !readings[i].value() && !readings[i].error())
  const none = (): string => {
    const failed = names().filter((_, i) => !readings[i].value())
    if (failed.length) return `${listed(failed.map(shortRepo))} could not be read`
    return names().length
      ? `No agent has ${every() ? 'a' : 'a recent'} pull request open in ${listed(names().map(shortRepo))}`
      : 'No repository to look in'
  }
  const w = useWidget<typeof agents>()
  const me = () => pending.value()?.viewer as Person
  // One line each: three stand in M.
  const most = () => Math.max(1, Math.floor((w.box().h ?? 0) / 32) || (w.size() === 'L' ? 8 : 3))
  return (
    <Widget testTag="agents" badge={all().length ? `${all().length}${every() ? '' : '+'} open` : undefined} open="root">
      <Ready of={pending}>
        {() => (
          <Show
            when={all().length}
            fallback={
              <Column weight={1} justify="center" align="center">
                <Show
                  when={busy()}
                  fallback={
                    <Text testTag="agents-none" tone="muted" align="center" padding={16}>
                      {none()}
                    </Text>
                  }
                >
                  <Spinner />
                </Show>
              </Column>
            }
          >
            <Column weight={1}>
              <For each={all().slice(0, most())}>
                {(c, i) => (
                  <>
                    <Divider visible={i() > 0} />
                    <Row testTag={`by-agent-${c.number}`} gap={12} align="center" padding={[6, 0]}>
                      <Text weight={1} maxLines={1} onPress={() => open(c)}>
                        {c.title}
                      </Text>
                      <Text role="small" tone={shortly(c, me()).tone} maxLines={1}>
                        {shortly(c, me()).text}
                      </Text>
                    </Row>
                  </>
                )}
              </For>
            </Column>
          </Show>
        )}
      </Ready>
    </Widget>
  )
}
