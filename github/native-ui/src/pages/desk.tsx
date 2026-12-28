/** The first page on a wide screen (G18): what waits, the one picked, and what to do about it, side by side. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  type JSX,
  ListDetail,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Sheet,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { MenuItem } from '../actions'
import { type Item, keyOf, type Ref } from '../model/api'
import { count, nameOf } from '../model/say'
import { Gone, InFront, isRead, stillIn, useSeen } from '../seen'
import { artifactsSlot, itemSlot, overviewSlot, type Paged, useFirst, useSlot } from '../store'
import { KeptBack, keptSaid, LabelBadge, LateLine, LoadMore, nothingWaits, Read, Section, under, Who } from '../ui'
import { IssueFooter, IssueSide, IssueView } from './issue'
import { itemMenu } from './item'
import { About, type Answers, Checks, FileList, PullFooter, PullView, Stands, Strip, Ties } from './pull'
import { NewIssue } from './repo'
import { Find, type Group, isOpen, type Looking, matches, Sections, Steps } from './sections'
import { Answer, comments, ReadItem, Size, Talk } from './shared'

/** Everything open costs a reading per repository. */
const MOST = 12

export function DeskPage(props: {
  of: Paged
  by: Looking
  /** The buttons over the page, with what the menu has besides. */
  actions: (own: () => MenuItem[]) => JSX.Element
  children?: JSX.Element
}) {
  const [every, setEvery] = createSignal(false)
  const [picked, setPicked] = createSignal<Ref | null>(null)
  const [writing, setWriting] = createSignal(false)
  const value = () => props.of.value()
  const repos = () => value()?.repos ?? []
  const mine = createMemo(() => repos().reduce((n, r) => n + r.items.length, 0))
  const all = createMemo(() => repos().reduce((n, r) => n + r.prs + r.issues, 0))
  const groups = createMemo<Group[]>(() =>
    every()
      ? repos().map((r, i) => {
          const o = i < MOST ? overviewSlot(r.repo, {}).value() : null
          const cards = [...(o?.prs ?? []), ...(o?.issues ?? [])]
          return {
            repo: r.repo,
            problem: r.problem,
            cards: cards.filter((c) => matches(c, props.by.query(), props.by.me())),
          }
        })
      : props.by.groups(),
  )
  // Two at a time: twelve answers at once are too much for one step of the script.
  const turn = createMemo(() => {
    const at = repos().findIndex((r, i) => {
      const s = i < MOST ? overviewSlot(r.repo, {}) : null
      return !s?.value() && !s?.error()
    })
    return Math.min(MOST, at < 0 ? MOST : at + 2)
  })
  const flat = createMemo(() => groups().flatMap((g) => (isOpen(g.repo, props.by) ? g.cards : [])))
  // The one beside the list stays until the person moves on, also the first, which nobody picked.
  // One that only this device had goes when what was read has it no more.
  let lent = false
  const now = createMemo<Ref | null>((was) => {
    const p = value()
    if (!p || picked()) return p ? picked() : null
    if (was && !(lent && !stillIn(p, was))) {
      if (isRead(p, was)) lent = false
      return was
    }
    lent = p.kept
    return flat()[0] ?? null
  })
  createEffect(() => {
    if (!value()) setPicked(null)
  })
  /** What it says of the one beside the list once that left it. */
  const left = () => {
    const [p, r] = [value(), now()]
    return !!p && !!r && !props.by.some() && !every() && !stillIn(p, r)
  }
  const key = () => (now() ? keyOf(now() as Ref) : '')
  const step = (by: number) => {
    const list = flat()
    const at = list.findIndex((c) => keyOf(c) === key())
    const next = list[at < 0 ? 0 : at + by]
    if (next) setPicked(next)
  }
  let answers: Answers | null = null
  const roomy = () => !under(1100)
  return (
    <Page
      title={mine() ? `${mine()}${props.of.more() ? '+' : ''} ${mine() === 1 ? 'waits' : 'wait'} for you` : 'GitHub'}
      subtitle={
        value()
          ? keptSaid(props.of) ||
            (mine()
              ? `in ${count(repos().filter((r) => r.items.length).length, 'repository', 'repositories')}`
              : nothingWaits(props.of).title)
          : undefined
      }
      actions={
        <>
          <Button
            testTag="new-issue"
            kind="outline"
            small
            icon="plus"
            visible={roomy() && repos().length > 0}
            enabled={!value()?.kept}
            onPress={() => setWriting(true)}
          >
            New issue
          </Button>
          {props.actions(() =>
            roomy() || !repos().length || value()?.kept
              ? []
              : [['New issue', 'plus', () => setWriting(true)] as MenuItem],
          )}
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
            <Show when={props.by.finding()}>
              <Find by={props.by} />
            </Show>
            <Steps by={props.by} off={every()} onPick={() => setEvery(false)}>
              <Chip
                testTag="step-open"
                text={`Everything open ${all()}`}
                selected={every()}
                onPress={() => setEvery(true)}
              />
            </Steps>
            <LateLine of={props.of} />
            <KeptBack problems={value()?.problems} />
            <Read of={props.of}>
              <Sections
                testTag="desk-list"
                of={props.of}
                by={props.by}
                groups={groups()}
                every={every()}
                on={key()}
                onPress={setPicked}
                footer={
                  <Show when={!every()}>
                    <LoadMore of={props.of} />
                  </Show>
                }
              />
            </Read>
            <Column visible={mine() > 0} padding={[8, 16, 12, 16]}>
              <Button testTag="go-through" kind="primary" onPress={() => void iii.nav.push('next')}>
                Go through them
              </Button>
            </Column>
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
          // Before anything is read nobody knows whether something waits.
          <Show when={props.of.value()}>
            <EmptyState
              testTag="none-beside"
              icon="git-pull-request"
              title={nothingWaits(props.of).title}
              description={
                nothingWaits(props.of).sure
                  ? 'What does shows here, with what to do about it.'
                  : nothingWaits(props.of).detail
              }
            />
          </Show>
        }
      />
      <Sheet testTag="writing" open={writing()} title="New issue" onDismiss={() => setWriting(false)}>
        <Show when={writing()}>
          <NewIssue
            repo={now()?.repo ?? repos()[0]?.repo ?? ''}
            among={props.of}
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
  useFirst(() => props.at, artifacts.value)
  // Beside a list: under this the state goes over the text, as on a phone.
  const tight = () => under(1100)
  props.bind(null)
  let more: NodeRef | undefined
  return (
    <InFront.Provider value={seen}>
      <ReadItem of={item} at={props.at}>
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
      </ReadItem>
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
