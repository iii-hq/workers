/** The first page on a wide screen (G18): what waits, the one picked, and what to do about it, side by side. */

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
  EmptyState,
  For,
  type Hue,
  IconButton,
  iii,
  type JSX,
  List,
  ListDetail,
  ListRow,
  lastPerKey,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Text,
  TextField,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { cardMenu, openRepo } from '../actions'
import { type Card, type Item, keyOf, type Person, type Ref, urlOf } from '../model/api'
import { count, nameOf, notRead, shortRepo } from '../model/say'
import { Gone, InFront, stillIn, useSeen } from '../seen'
import { artifactsSlot, itemSlot, overviewSlot, usePages, useSlot } from '../store'
import { KeptBack, LabelBadge, LateLine, LoadMore, nothingWaits, Read, Section, under, Who } from '../ui'
import { IssueFooter, IssueSide, IssueView } from './issue'
import { itemMenu } from './item'
import { About, type Answers, Checks, FileList, PullFooter, PullView, Size, Stands, Strip, Ties } from './pull'
import { NewIssue } from './repo'
import { itemRow, matches } from './repos'
import { Answer, comments, Talk } from './shared'

interface DeskRow {
  key: string
  kind: 0 | 1
  title: string
  detail: string
  tone: Tone
  who: string
  icon: string | null
  hue: Hue
  on: boolean
  at: number | null
}

/** Everything open costs a reading per repository. */
const MOST = 12

export function DeskPage(props: { onSettings: (anchor: NodeRef | null) => void; children?: JSX.Element }) {
  const pending = usePages()
  const [every, setEvery] = createSignal(false)
  const [query, setQuery] = createSignal('')
  const [picked, setPicked] = createSignal<Ref | null>(null)
  const [writing, setWriting] = createSignal(false)
  const me = () => pending.value()?.viewer as Person
  const repos = () => pending.value()?.repos ?? []
  const mine = createMemo(() => repos().reduce((n, r) => n + r.items.length, 0))
  const all = createMemo(() => repos().reduce((n, r) => n + r.prs + r.issues, 0))
  /** What waits is one list, the last updated first; everything open is by repository. */
  const newest = createMemo(() =>
    repos()
      .flatMap((r) => r.items)
      .filter((c) => matches(c, query(), me()))
      .sort((a, b) => (b.updated ?? 0) - (a.updated ?? 0)),
  )
  const groups = createMemo(() =>
    repos()
      .map((r, i) => {
        const o = every() && i < MOST ? overviewSlot(r.repo, {}).value() : null
        const cards = every() ? [...(o?.prs ?? []), ...(o?.issues ?? [])] : r.items
        return { repo: r.repo, problem: r.problem, cards: cards.filter((c) => matches(c, query(), me())) }
      })
      .filter((g) => g.cards.length || (g.problem && !query().trim())),
  )
  // Two at a time: twelve answers at once are too much for one step of the script.
  const turn = createMemo(() => {
    const at = repos().findIndex((r, i) => {
      const s = i < MOST ? overviewSlot(r.repo, {}) : null
      return !s?.value() && !s?.error()
    })
    return Math.min(MOST, at < 0 ? MOST : at + 2)
  })
  const flat = createMemo(() => (every() ? groups().flatMap((g) => g.cards) : newest()))
  // The one beside the list stays until the person moves on, also the first, which nobody picked.
  const now = createMemo<Ref | null>((was) => (pending.value() ? (picked() ?? was ?? flat()[0] ?? null) : null))
  createEffect(() => {
    if (!pending.value()) setPicked(null)
  })
  /** What it says of the one beside the list once that left it. */
  const left = () => {
    const [p, r] = [pending.value(), now()]
    return !!p && !!r && !query().trim() && !every() && !stillIn(p, r)
  }
  const key = () => (now() ? keyOf(now() as Ref) : '')
  const rows = createList<DeskRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    const out: DeskRow[] = []
    const add = (c: Card, place = '') => {
      const r = itemRow(c, me())
      out.push({
        key: r.key,
        kind: 1,
        title: r.title,
        detail: place + r.detail,
        tone: r.tone,
        who: r.who,
        icon: r.icon,
        hue: r.hue,
        on: r.key === key(),
        at: r.at,
      })
    }
    if (!every()) for (const c of newest()) add(c, `${shortRepo(c.repo)} · `)
    for (const g of groups()) {
      // One that could not be read says so, also under the list.
      if (!every() && !g.problem) continue
      out.push({
        key: g.repo,
        kind: 0,
        title: g.repo,
        detail: g.problem ? notRead(g.problem) : String(g.cards.length),
        tone: g.problem ? 'warning' : 'muted',
        who: shortRepo(g.repo),
        icon: null,
        hue: 'none',
        on: false,
        at: null,
      })
      if (every()) for (const c of g.cards) add(c)
    }
    rows.set(lastPerKey(out, 'key'))
  })
  const card = (k: string): Card | undefined => flat().find((c) => keyOf(c) === k)
  const step = (by: number) => {
    const list = flat()
    const at = list.findIndex((c) => keyOf(c) === key())
    const next = list[at < 0 ? 0 : at + by]
    if (next) setPicked(next)
  }
  let answers: Answers | null = null
  let more: NodeRef | undefined
  const under = () =>
    pending.value()
      ? mine()
        ? `${mine()} ${mine() === 1 ? 'waits' : 'wait'} for you in ${count(repos().filter((r) => r.items.length).length, 'repository', 'repositories')}`
        : nothingWaits(pending).title
      : undefined
  return (
    <Page
      title="GitHub"
      subtitle={under()}
      actions={
        <>
          <Button
            testTag="go-through"
            kind="outline"
            small
            visible={mine() > 0}
            onPress={() => void iii.nav.push('next')}
          >
            Go through them
          </Button>
          <Button
            testTag="new-issue"
            kind="outline"
            small
            icon="plus"
            visible={repos().length > 0}
            onPress={() => setWriting(true)}
          >
            New issue
          </Button>
          <IconButton
            testTag="more"
            ref={more}
            icon="ellipsis-vertical"
            label="More"
            onPress={() => props.onSettings(more ?? null)}
          />
        </>
      }
      shortcuts={[
        { id: 'down', keys: 'j', label: 'The next one' },
        { id: 'up', keys: 'k', label: 'The one before' },
        { id: 'approve', keys: 'a', label: 'Approve' },
        { id: 'merge', keys: 'm', label: 'Merge' },
      ]}
      onShortcut={(id) => {
        if (id === 'down') step(1)
        else if (id === 'up') step(-1)
        else if (id === 'approve') answers?.yes()
        else answers?.merge()
      }}
    >
      <Show when={every()}>
        <For each={repos().slice(0, turn())}>{(r) => <Follow repo={r.repo} />}</For>
      </Show>
      <ListDetail
        testTag="desk"
        listTitle="GitHub"
        showDetail={!!now()}
        list={
          <Column weight={1}>
            <Column gap={10} padding={[12, 16]}>
              <Segmented
                testTag="which"
                options={
                  pending.value()
                    ? [`For you ${mine()}${pending.more() ? '+' : ''}`, `All open ${all()}`]
                    : ['For you', 'All open']
                }
                selected={every() ? 1 : 0}
                onSelect={(i: number) => setEvery(i === 1)}
              />
              <TextField
                testTag="query"
                leadingIcon="search"
                placeholder="A title, a number, a person"
                value={query()}
                clearable
                autocorrect={false}
                onChange={setQuery}
              />
            </Column>
            <LateLine of={pending} />
            <KeptBack problems={pending.value()?.problems} />
            <Read of={pending}>
              <List
                testTag="desk-list"
                weight={1}
                source={rows}
                templates={[
                  (row) => (
                    <ListRow
                      title={row.title}
                      leading={<Avatar name={row.who} shape="rounded" size={28} />}
                      trailing={<Text role="codeSmall" tone={row.tone} text={row.detail} />}
                      onPress={(r: DeskRow) => openRepo(r.key)}
                    />
                  ),
                  (row) => (
                    <ListRow
                      title={row.title}
                      subtitle={row.detail}
                      subtitleTone={row.tone}
                      selected={row.on}
                      leading={<Avatar name={row.who} hue={row.hue} icon={row.icon} size={28} />}
                      trailing={<Timestamp at={row.at} style="short" role="codeSmall" tone="muted" />}
                      onPress={(r: DeskRow) => setPicked(card(r.key) ?? null)}
                      onLongPress={(r: DeskRow) => {
                        const c = card(r.key)
                        if (c) void cardMenu(c)
                      }}
                    />
                  ),
                ]}
                footer={
                  <Show when={!every()}>
                    <LoadMore of={pending} />
                  </Show>
                }
                empty={
                  <EmptyState
                    testTag="empty"
                    icon="inbox"
                    title={
                      query().trim() ? 'Nothing with that' : every() ? 'Nothing is open' : nothingWaits(pending).title
                    }
                    description={
                      query().trim()
                        ? 'It looks in titles, numbers and people.'
                        : every()
                          ? `In the ${count(Math.min(repos().length, MOST), 'repository', 'repositories')} looked at.`
                          : nothingWaits(pending).detail
                    }
                  />
                }
              />
            </Read>
          </Column>
        }
        detail={
          <Show when={key()} keyed>
            <One
              at={now() as Ref}
              left={left()}
              next={flat().length ? () => step(1) : undefined}
              bind={(a) => (answers = a)}
            />
          </Show>
        }
        emptyDetail={
          <EmptyState
            icon="git-pull-request"
            title={nothingWaits(pending).title}
            description={
              nothingWaits(pending).sure
                ? 'What does shows here, with what to do about it.'
                : nothingWaits(pending).detail
            }
          />
        }
      />
      <Sheet testTag="writing" open={writing()} title="New issue" onDismiss={() => setWriting(false)}>
        <Show when={writing()}>
          <NewIssue
            repo={now()?.repo ?? repos()[0]?.repo ?? ''}
            among={pending}
            triage
            onDone={() => setWriting(false)}
          />
        </Show>
      </Sheet>
      {props.children}
    </Page>
  )
}

/** Keeps a repository's list read while everything open is on screen. */
function Follow(props: { repo: string }) {
  useSlot(() => overviewSlot(props.repo, {}))
  return null
}

/** The one picked: its text and what was said, and beside them its state and the answers it takes. */
function One(props: { at: Ref; left: boolean; next?: () => void; bind: (a: Answers | null) => void }) {
  const item = useSlot(() => itemSlot(props.at))
  const seen = useSeen(item, { whole: () => true })
  const Left = (p: { item: Item }) => (
    <Show when={props.left && !p.item.card.waits}>
      <Gone item={p.item} me={p.item.viewer} next={props.next} />
    </Show>
  )
  const artifacts = useSlot(() => (item.value()?.pull ? artifactsSlot(props.at) : null))
  // Beside a list: under this the state goes over the text, as on a phone.
  const tight = () => under(1100)
  props.bind(null)
  let more: NodeRef | undefined
  return (
    <InFront.Provider value={seen}>
      <Read of={item} on={urlOf(props.at)}>
        {(i: Accessor<Item>) => (
          <Show
            when={!tight()}
            fallback={
              <Column weight={1}>
                <Column padding={[12, 16, 0, 16]} visible={props.left && !i().card.waits}>
                  <Left item={i()} />
                </Column>
                <Show when={i().pull} fallback={<IssueView item={i()} reading={item} />}>
                  <PullView item={i()} reading={item} />
                </Show>
                <Divider />
                <Show when={i().pull} fallback={<IssueFooter item={i()} />}>
                  <PullFooter item={i()} seen={seen} bind={props.bind} />
                </Show>
              </Column>
            }
          >
            <Row weight={1} align="stretch">
              <Scroll weight={1} testTag="one">
                <Column gap={20} padding={[20, 28]}>
                  <LateLine of={item} />
                  <Left item={i()} />
                  <Head
                    item={i()}
                    more={
                      <IconButton
                        testTag="item-more"
                        ref={more}
                        icon="ellipsis-vertical"
                        label={`More for #${props.at.number}`}
                        onPress={() => void itemMenu(more ?? null, i(), item)}
                      />
                    }
                  />
                  <Show when={i().pull}>
                    <Strip all at={props.at} of={artifacts.value()} />
                  </Show>
                  <About item={i()} artifacts={artifacts} bare />
                  <Divider />
                  <Section title="Conversation" aside={i().earlier ? undefined : comments(i())}>
                    <Column gap={18} padding={[8, 0]}>
                      <Talk item={i()} at={props.at} />
                      <Answer item={i()} />
                    </Column>
                  </Section>
                </Column>
              </Scroll>
              <Divider vertical />
              <Scroll width={320} testTag="side">
                <Column gap={20} padding={16}>
                  <Show when={i().pull} fallback={<IssueSide item={i()} />}>
                    <Stands item={i()} reading={item} />
                    <PullFooter item={i()} seen={seen} stacked bind={props.bind} />
                    <Section title="Checks">
                      <Checks item={i()} />
                    </Section>
                    <Section title="Files">
                      <FileList at={props.at} item={item} />
                    </Section>
                    <Ties item={i()} />
                  </Show>
                </Column>
              </Scroll>
            </Row>
          </Show>
        )}
      </Read>
    </InFront.Provider>
  )
}

function Head(props: { item: Item; more: JSX.Element }) {
  const card = () => props.item.card
  return (
    <Column gap={8}>
      <Row align="center">
        <Text role="codeSmall" tone="muted" weight={1}>
          {`${card().repo} #${card().number}`}
        </Text>
        {props.more}
      </Row>
      <Text testTag="title" role="display" selectable>
        {card().title}
      </Text>
      <Row gap={8} align="center" wrap>
        <Who who={card().author} size={24} />
        <Text tone="muted">{nameOf(card().author)}</Text>
        <Timestamp at={card().created} style="relative" tone="muted" />
        <For each={card().labels}>{(l) => <LabelBadge label={l} />}</For>
        <Show when={card().pr}>
          <Size additions={card().pr?.additions ?? 0} deletions={card().pr?.deletions ?? 0} />
        </Show>
      </Row>
    </Column>
  )
}
