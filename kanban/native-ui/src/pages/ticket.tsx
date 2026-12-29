/**
 * A ticket: its title, the sentence of its state (each part opens its own
 * choice), what it asks the person, what it says, what done means, its
 * subtasks and the conversation, with a line to write to it. On a wide screen
 * the tickets that wait stand on one side and what it belongs to on the
 * other; both can be closed. The arrows go through what waits.
 */

import {
  Avatar,
  Blocks,
  type Bound,
  Button,
  Card,
  Checkbox,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  itemHandler,
  type JsonObject,
  List,
  ListRow,
  Markdown,
  type NodeRef,
  onCleanup,
  Page,
  Pin,
  Ring,
  Road,
  Row,
  Scroll,
  Segmented,
  Sentence,
  Show,
  Spinner,
  StatusPanel,
  Steps,
  Text,
  TextField,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import { approve, sendBack, tell } from '../actions'
import type { Brief, Claim, Summary, Ticket } from '../api'
import { restoreChoices, setOpened, sides, toggleSide } from '../choices'
import { createOpenRows, forYou, names, rowBase, rowContext } from '../derived'
import { createDesk, type Desk } from '../desk'
import { createFeeder } from '../feed'
import { last, pillIcon, plural, projectHue, statusLabel } from '../format'
import { isAlone, keep, rooted } from '../ground'
import { type Item, milestoneItem } from '../items'
import { milestoneMenu } from '../milestones'
import type { PlanCount } from '../overview'
import { when } from '../pulse'
import { createRowCache, planWords, type TicketRow } from '../rows'
import { doneWarning } from '../rules'
import { stateSentence } from '../says'
import { squareOf } from '../stages'
import { agentOf, columns, meta, named, online, projectOf, signed, summaryOf } from '../state'
import { Ago, EDGE, Face, isWide, room, Swatch } from '../ui'
import { QuestionCard } from './question'

/** Below this there is room for one side only: what it belongs to goes with the ticket's own words. */
const BOTH_SIDES = 1080
const LEFT = 300
const RIGHT = 312
/** The longest line of a ticket's text. */
const MEASURE = 720

type Queue = 'waits' | 'open'

export function TicketPage(props: { params: JsonObject }) {
  const [key, setKey] = createSignal(typeof props.params.key === 'string' ? props.params.key : '')
  /** The first page of a tab, or over it: one ticket, with nothing beside it to go to. */
  const alone = createMemo(() => isAlone(props.params))
  const desk = createMemo(() => {
    const k = key()
    return untrack(() => createDesk(k, alone))
  })
  createEffect(() => {
    // The root keeps the board for the pages over it.
    if (!rooted()) onCleanup(keep())
  })
  if (untrack(alone)) void restoreChoices()
  let menuButton: NodeRef | undefined

  // ── The tickets it is one of ────────────────────────────────────────────

  const openRows = createOpenRows(() => !alone())
  const isIn = (rows: readonly Summary[]) => rows.findIndex((t) => t.key === key())
  const [queue, setQueue] = createSignal<Queue>(isIn(forYou()) >= 0 ? 'waits' : 'open')
  const rows = () => (alone() ? [] : queue() === 'waits' ? forYou() : openRows())
  /**
   * Where it is in the queue. One that left it (it was answered) keeps its place, between the ones it was between:
   * those can go too.
   */
  const place = createMemo<{ at: number; here: boolean; was: string[] }>(
    (before) => {
      const keys = rows().map((t) => t.key)
      const at = keys.indexOf(key())
      if (at >= 0) return { at, here: true, was: keys }
      const { was } = before
      const there = new Map(keys.map((k, i) => [k, i]))
      const own = was.indexOf(key())
      const next = was.slice(own + 1).find((k) => there.has(k))
      const previous = last(was.slice(0, Math.max(0, own)).filter((k) => there.has(k)))
      return { at: there.get(next ?? '') ?? (there.get(previous ?? '') ?? -1) + 1, here: false, was }
    },
    { at: 0, here: false, was: [] },
  )
  const nextOf = () => rows()[place().here ? place().at + 1 : place().at]
  const previousOf = () => rows()[place().at - 1]
  const go = (t: Summary | undefined) => {
    if (!t || t.key === key()) return
    setOpened(t.key)
    setKey(t.key)
  }

  const left = () => isWide() && room() >= BOTH_SIDES && sides().list && !alone()
  const right = () => isWide() && sides().about
  const ticket = () => desk().ticket()
  const project = () => projectOf(ticket()?.project_id)

  const subtitle = () => {
    if (desk().deleted()) return 'Deleted'
    if (isWide()) return null
    const many = rows().length
    return place().here && many > 1 ? `${place().at + 1} of ${many} ${queue() === 'waits' ? 'for you' : 'open'}` : null
  }

  return (
    <Page
      testTag="ticket"
      title={ticket()?.key ?? key()}
      subtitle={subtitle()}
      subtitleMono={false}
      leading={
        <Show when={isWide()}>
          <Row gap={10}>
            <IconButton
              testTag="side-list"
              visible={room() >= BOTH_SIDES && !alone()}
              icon="panel-left"
              label={sides().list ? 'Hide the other tickets' : 'Show the other tickets'}
              active={sides().list}
              onPress={() => toggleSide('list')}
            />
            <Show when={project()}>
              {(p: () => { name: string; color: string | null }) => (
                <Row gap={8} width={Math.min(180, 24 + p().name.length * 8)}>
                  <Swatch block={squareOf(projectHue(p().color))} label="" />
                  <Text
                    testTag="its-project"
                    role="body"
                    tone="secondary"
                    maxLines={1}
                    weight={1}
                    onPress={alone() ? () => desk().openProject() : undefined}
                  >
                    {p().name}
                  </Text>
                </Row>
              )}
            </Show>
          </Row>
        </Show>
      }
      actions={[
        <IconButton
          testTag="previous"
          visible={isWide() && !alone()}
          icon="chevron-up"
          label="Previous ticket"
          enabled={!!previousOf()}
          onPress={() => go(previousOf())}
        />,
        <IconButton
          testTag="next"
          visible={(isWide() && !alone()) || !!nextOf()}
          icon={isWide() ? 'chevron-down' : 'chevron-right'}
          label="Next ticket"
          enabled={!!nextOf()}
          onPress={() => go(nextOf())}
        />,
        <IconButton
          testTag="side-about"
          visible={isWide()}
          icon="panel-right"
          label={sides().about ? 'Hide what it belongs to' : 'Show what it belongs to'}
          active={sides().about}
          onPress={() => toggleSide('about')}
        />,
        <IconButton
          testTag="ticket-menu"
          ref={(node) => {
            menuButton = node
          }}
          visible={!!ticket()}
          icon="ellipsis-vertical"
          label="Ticket menu"
          onPress={() => {
            const back = previousOf()
            void desk().menu(
              menuButton ?? null,
              alone() && project()
                ? [[{ label: 'Open its project', icon: 'folder' }, () => desk().openProject()]]
                : !isWide() && back
                  ? [[{ label: 'Previous ticket', icon: 'arrow-left' }, () => go(back)]]
                  : [],
            )
          }}
        />,
      ]}
      top={
        <Show when={desk().deleted()}>
          <StatusPanel
            testTag="deleted"
            variant="warn"
            headline="This ticket was deleted"
            detail="It is off the board, and its words and comments are kept."
            padding={[8, EDGE]}
            action={
              <Button testTag="restore" small enabled={desk().free()} onPress={() => void desk().toggleDeleted()}>
                Restore
              </Button>
            }
          />
        </Show>
      }
      bottom={
        <Show when={!isWide()}>
          <Composer desk={desk()} />
        </Show>
      }
      shortcuts={
        alone()
          ? []
          : [
              { id: 'next', keys: 'j', label: 'Next ticket' },
              { id: 'previous', keys: 'k', label: 'Previous ticket' },
            ]
      }
      onShortcut={(id: string) => go(id === 'next' ? nextOf() : previousOf())}
    >
      <Row weight={1} align="stretch">
        <Show when={left()}>
          <Others open={openRows()} queue={queue()} onQueue={setQueue} current={key()} onOpen={go} />
          <Divider vertical />
        </Show>
        <Column weight={1}>
          {/* Keyed: another ticket starts at its top. */}
          <Show when={desk()} keyed>
            {(d: Desk) => (
              <>
                <Body desk={d} aside={right()} room={room() - (left() ? LEFT : 0) - (right() ? RIGHT : 0)} />
                <Show when={isWide()}>
                  <Composer desk={d} room={room() - (left() ? LEFT : 0) - (right() ? RIGHT : 0)} />
                </Show>
              </>
            )}
          </Show>
        </Column>
        <Show when={right() && ticket()}>
          <Divider vertical />
          <About desk={desk()} />
        </Show>
      </Row>
    </Page>
  )
}

/** The space at the sides of a wide ticket's text, so that its lines stay readable. */
const margin = (width: number) => Math.max(EDGE, Math.min(200, Math.round((width - 80 - MEASURE) / 2)))

// ── The others ──────────────────────────────────────────────────────────────

/** Beside the ticket: what waits for the person, or everything open. */
function Others(props: {
  open: readonly Summary[]
  queue: Queue
  onQueue: (queue: Queue) => void
  current: string
  onOpen: (t: Summary | undefined) => void
}) {
  const source = createList<TicketRow>({ key: 'key', kind: 'kind' })
  const rowOf = createRowCache()
  const feed = createFeeder()
  const rows = () => (props.queue === 'waits' ? forYou() : props.open)
  createEffect(() => {
    const ctx = { ...rowContext(), selected: props.current }
    const base = rowBase()
    const all = rows()
    feed(
      source,
      all.map((t) => t.id),
      (i) => rowOf(all[i], ctx, base),
    )
  })
  const open = (item: TicketRow) => props.onOpen(rows().find((t) => t.id === item.key))
  const Other = (p: { row: Bound<TicketRow> }) => (
    <ListRow
      title={p.row.title}
      titleLines={2}
      subtitle={p.row.under}
      subtitleTone={p.row.nowTone}
      selected={p.row.selected}
      padding={[4, 14]}
      onPress={open}
      leading={<Face row={p.row} size={22} />}
      trailing={<Ago at={p.row.at} />}
    />
  )
  return (
    <Column width={LEFT} testTag="others">
      <Row padding={[10, 12]}>
        <Segmented
          testTag="queue"
          weight={1}
          options={[`For you ${forYou().length}`, `Open ${props.open.length}`]}
          selected={props.queue === 'waits' ? 0 : 1}
          onSelect={(i: number) => props.onQueue(i === 0 ? 'waits' : 'open')}
        />
      </Row>
      <List
        testTag="others-list"
        weight={1}
        source={source}
        dividers
        templates={[(row) => <Other row={row} />, (row) => <Other row={row} />]}
        empty={
          <Text role="small" tone="muted" padding={[16, 14]}>
            {props.queue === 'waits' ? 'Nothing waits for you.' : 'Nothing is open.'}
          </Text>
        }
      />
    </Column>
  )
}

// ── What it belongs to ──────────────────────────────────────────────────────

/** Its labels, what an agent put on it, and the project or the release it could have. */
function Tags(props: { desk: Desk; ticket: Ticket }) {
  const d = () => props.desk
  return (
    <Row gap={6} wrap testTag="tags">
      <For each={props.ticket.labels}>
        {(label) => <Chip text={label} enabled={d().editable()} onPress={() => void d().labelMenu(label)} />}
      </For>
      <For each={props.ticket.pills}>{(pill) => <Chip icon={pillIcon(pill.icon)} text={pill.text} />}</For>
      <Chip testTag="add-label" icon="plus" text="Label" enabled={d().editable()} onPress={() => void d().addLabel()} />
      <Chip
        testTag="add-project"
        visible={!props.ticket.project_id}
        icon="plus"
        text="Project"
        enabled={d().editable()}
        onPress={() => void d().change('project', null)}
      />
      <Chip
        testTag="add-milestone"
        visible={!!props.ticket.project_id && !props.ticket.milestone_ids.length}
        icon="plus"
        text="Milestone"
        enabled={d().editable()}
        onPress={() => void d().change('milestones', null)}
      />
      <Chip
        testTag="add-release"
        visible={!props.ticket.release_id}
        icon="plus"
        text="Release"
        enabled={d().editable()}
        onPress={() => void d().change('release', null)}
      />
      <Chip
        testTag="add-after"
        visible={!!props.ticket.waited_by}
        icon="plus"
        text="After"
        enabled={d().editable()}
        onPress={() => void d().addAfter()}
      />
    </Row>
  )
}

const STEP_STATES = { done: 'done', doing: 'active', waits: 'blocked', todo: 'pending' } as const

/** What happened to it, and when, in the host's words and the person's timezone. */
const When = (props: { said: string; at: string; testTag?: string }) => (
  <Row gap={12} testTag={props.testTag}>
    <Text role="small" tone="muted" weight={1}>
      {props.said}
    </Text>
    <Timestamp at={Date.parse(props.at) || null} style="relative" role="small" tone="muted" />
  </Row>
)
const by = (id: string, owner?: string | null) => (id === 'user' ? 'you' : signed(id, owner))
const Born = (props: { ticket: Ticket }) => (
  <When said={`Created by ${by(props.ticket.created_by)}`} at={props.ticket.created_at} />
)
/** Who works on it now: they said so, for nobody else to start. */
const Taken = (props: { ticket: Ticket }) => (
  <Show when={props.ticket.claim}>
    {(claim: () => Claim) => (
      <When testTag="claim" said={`Taken by ${by(claim().by, claim().owner)}`} at={claim().at} />
    )}
  </Show>
)

function About(props: { desk: Desk }) {
  const t = () => props.desk.ticket()
  /** What it is at, in the agent's words, where they say more than the step. */
  const doing = () => props.desk.said()?.work?.doing ?? t()?.plan?.doing ?? undefined
  return (
    <Column width={RIGHT} testTag="about">
      <Show when={t()}>
        {(ticket: () => Ticket) => (
          <Scroll>
            <Column gap={24} padding={[18, EDGE]}>
              <Show when={props.desk.ring()}>
                {(ring: () => Item) => <Standing row={live(ring)} desk={props.desk} />}
              </Show>
              <Show when={props.desk.steps().length > 0}>
                <Column gap={10}>
                  <Row gap={8}>
                    <Text role="smallStrong">Plan</Text>
                    <Text role="small" tone="muted" weight={1}>
                      {ticket().plan ? planWords(ticket().plan as PlanCount) : ''}
                    </Text>
                  </Row>
                  <Steps
                    testTag="plan"
                    items={props.desk.steps().map((s) => ({
                      title: s.title,
                      state: STEP_STATES[s.state],
                      end: s.end,
                      ...(s.state === 'doing' && doing() !== s.title && { detail: doing() }),
                    }))}
                  />
                </Column>
              </Show>
              <Show when={props.desk.milestones().length > 0}>
                <Column gap={10}>
                  <For each={props.desk.milestones()}>
                    {(m) => (
                      <Standing
                        row={live(() => milestoneItem(m, ticket().id, props.desk.hue(), when()))}
                        desk={props.desk}
                      />
                    )}
                  </For>
                </Column>
              </Show>
              <Column gap={10}>
                <Text role="smallStrong">Labels</Text>
                <Tags desk={props.desk} ticket={ticket()} />
              </Column>
              <Show when={props.desk.links().length + props.desk.ties().length > 0}>
                <Column gap={6}>
                  <Text role="smallStrong">Tied to it</Text>
                  <For each={props.desk.ties()}>
                    {(tie) =>
                      tie.isTie ? (
                        <TieRow row={live(() => tie)} desk={props.desk} />
                      ) : (
                        <Text role="small" tone="faint">
                          {tie.note}
                        </Text>
                      )
                    }
                  </For>
                  <For each={props.desk.links()}>
                    {(l) => (
                      <ListRow
                        testTag={`tied:${l.ticket.key}`}
                        title={l.ticket.title || l.ticket.key}
                        titleLines={2}
                        subtitle={`${l.ticket.key}, ${statusLabel(columns(), l.ticket.status)}, ${l.relation}`}
                        padding={[4, 0]}
                        onPress={() => props.desk.open(l.ticket.key)}
                      />
                    )}
                  </For>
                </Column>
              </Show>
              <Column gap={4}>
                <Born ticket={ticket()} />
                <When said="Changed" at={ticket().updated_at} />
              </Column>
            </Column>
          </Scroll>
        )}
      </Show>
    </Column>
  )
}

// ── The ticket ──────────────────────────────────────────────────────────────

function Body(props: { desk: Desk; aside: boolean; room: number }) {
  const d = props.desk
  const rows = createList<Item>({ key: 'key', kind: 'kind' })
  // Everything below the head is an item: the host draws only what is on screen.
  createEffect(() => rows.set(d.items(props.aside, isWide())))
  const pad = () => (isWide() ? margin(props.room) : EDGE)

  return (
    <Show
      // Its words are names: they come with it, not after it.
      when={named() && d.ticket()}
      fallback={
        <Show when={d.error()} fallback={<Spinner testTag="ticket-loading" padding={32} />}>
          {(message: () => string) => (
            <EmptyState
              testTag="ticket-error"
              icon="triangle-alert"
              title="That ticket could not be opened"
              description={message()}
              actions={
                <Button testTag="ticket-retry" enabled={online()} onPress={() => void d.read()}>
                  Retry
                </Button>
              }
            />
          )}
        </Show>
      }
    >
      {(t: () => Ticket) => (
        <List
          testTag="conversation"
          weight={1}
          source={rows}
          gap={8}
          contentPadding={[0, pad(), 20, pad()]}
          header={<Head desk={d} ticket={t()} aside={props.aside} />}
          templates={[
            (row) => (
              <Column gap={0}>
                <Standing row={row} desk={d} />
                <TieRow row={row} desk={d} />
              </Column>
            ),
            (row) => <CommentRow row={row} desk={d} />,
            (row) => (
              <Markdown
                testTag="description"
                selectable
                text={row.text}
                onLink={itemHandler((_item: Item, href: string) => d.openLink(href))}
              />
            ),
            (row) => <Part row={row} desk={d} />,
          ]}
          footer={
            <Column gap={4} padding={[10, 0]}>
              <Text role="small" tone="faint" visible={d.hiddenChanges() > 0}>
                {`${plural(d.hiddenChanges(), 'older change')} ${d.hiddenChanges() === 1 ? 'is' : 'are'} not here`}
              </Text>
              <Show when={!props.aside}>
                <Born ticket={t()} />
              </Show>
            </Column>
          }
        />
      )}
    </Show>
  )
}

/** Above the text: whose subtask it is, the title, its state and what it asks. */
function Head(props: { desk: Desk; ticket: Ticket; aside: boolean }) {
  const d = () => props.desk
  const t = () => props.ticket
  let sentence: NodeRef | undefined
  const State = () => (
    <Sentence
      testTag="state"
      role="heading"
      ref={(node) => {
        sentence = node
      }}
      parts={stateSentence(t(), columns(), names, d().deleted(), when().today)}
      onSelect={(slot: string) => void d().change(slot, sentence ?? null)}
    />
  )
  const Questions = () => (
    <For
      each={d()
        .questions()
        .map((q) => q.ask.id)}
    >
      {(id) => {
        const question = () =>
          d()
            .questions()
            .find((q) => q.ask.id === id)
        return (
          <Show when={question()}>
            {(q: () => ReturnType<Desk['questions']>[number]) => <QuestionCard question={q()} desk={d()} />}
          </Show>
        )
      }}
    </For>
  )
  return (
    <Column gap={14} padding={[isWide() ? 24 : 12, 0, 10, 0]}>
      <Show when={t().parent}>
        {(p: () => Brief) => (
          <Row gap={6}>
            <Icon name="corner-down-right" size={14} tone="muted" />
            <Text
              testTag="parent"
              role="small"
              tone="secondary"
              maxLines={1}
              weight={1}
              padding={[8, 0]}
              onPress={() => d().open(p().key)}
            >
              {`Part of ${p().key}, ${p().title}${p().deleted_at ? ' (deleted)' : ''}`}
            </Text>
            <Text role="small" tone="muted" visible={!!d().parentProgress()}>
              {d().parentProgress()}
            </Text>
          </Row>
        )}
      </Show>
      <Text testTag="title" role="title" size={isWide() ? 28 : 24} onPress={() => void d().edit('title')}>
        {t().title || t().key}
      </Text>
      {/* On a phone what it asks is seen before anything else. */}
      <Show
        when={isWide()}
        fallback={
          <>
            <Questions />
            <State />
          </>
        }
      >
        <State />
        <Questions />
      </Show>
      <Taken ticket={t()} />
      <Show when={d().said()?.ready && !d().deleted()}>
        <Ready desk={d()} ticket={t()} />
      </Show>
      <DoneWarning desk={d()} ticket={t()} />
      <Show when={!props.aside}>
        <Tags desk={d()} ticket={t()} />
      </Show>
    </Column>
  )
}

/** Everything it had to be is met: the person says it is done, or what is missing. */
function Ready(props: { desk: Desk; ticket: Ticket }) {
  const act = (work: (row: Summary) => Promise<void>) => () => void tell(() => work(summaryOf(props.ticket)))
  const total = () => props.ticket.met.total
  return (
    <Card testTag="ready" tone="attention" gap={12}>
      <Row gap={8}>
        <Icon name="circle-check" size={16} tone="attention" />
        <Text role="strong" weight={1}>
          {`Ready for you. ${total() === 1 ? 'The one point is' : `All ${total()} points are`} met.`}
        </Text>
      </Row>
      <Row gap={8}>
        <Button testTag="approve" weight={1} kind="primary" enabled={props.desk.free()} onPress={act(approve)}>
          Approve
        </Button>
        <Button testTag="send-back" weight={1} enabled={props.desk.free()} onPress={act(sendBack)}>
          Send it back
        </Button>
      </Row>
    </Card>
  )
}

/** What a template takes, from an item outside a list: each part follows it. */
const live = (item: () => Item): Bound<Item> =>
  new Proxy({}, { get: (_, key) => item()[key as keyof Item] }) as Bound<Item>

/** Template 0: how far it is (what done means inside, the plan around it), or a milestone it is in, its own block marked. */
function Standing(props: { row: Bound<Item>; desk: Desk }) {
  const r = props.row
  const alone = untrack(props.desk.alone)
  /** On its milestone: touched as a row of a list, or beside the ticket on its own, where no item comes with it. */
  const touch = (go: (id: string) => void) => (item?: Item) => {
    const id = item ? item.milestone : (untrack(() => r.milestone) as unknown)
    if (typeof id === 'string' && id) go(id)
  }
  const Said = (p: { words: Bound<Item>['inside']; on: Bound<Item>['hasInside']; what: string }) => (
    <Column gap={0} visible={p.on}>
      <Text role="smallStrong" text={p.words} />
      <Text role="small" tone="muted">
        {p.what}
      </Text>
    </Column>
  )
  return (
    <Column gap={0}>
      <Row testTag="progress" gap={18} padding={[10, 0]} visible={r.isRing}>
        <Ring
          size={112}
          label={r.count}
          hue={r.hue as never}
          parts={r.parts as never}
          total={r.total as never}
          arcs={r.arcs as never}
          text={r.text}
          unit={r.unit}
        />
        <Column gap={8} weight={1}>
          <Said words={r.inside} on={r.hasInside} what="Inside: what done means" />
          <Said words={r.outside} on={r.hasOutside} what="Outside: the plan" />
        </Column>
      </Row>
      <Card
        testTag="part-of"
        gap={10}
        visible={r.isMilestone}
        onPress={alone ? touch((id) => props.desk.openProject(id)) : undefined}
        onLongPress={touch((id) => void milestoneMenu(id, null, alone))}
      >
        <Row gap={10}>
          <Pin n={r.n as never} hue={r.hue as never} />
          <Text role="strong" maxLines={1} weight={1} text={r.heading} />
          <Icon name={r.metIcon} size={14} tone={r.metTone} />
          <Text role="small" tone={r.metTone} maxLines={1} text={r.note} />
        </Row>
        <Blocks
          size="line"
          hue={r.hue as never}
          items={r.blocks as never}
          selected={r.own}
          label={r.count}
          visible={r.hasBlocks}
        />
        <Road
          hue={r.hue as never}
          label={r.roadLabel}
          words={r.road as never}
          from={r.from as never}
          due={r.due as never}
          lands={r.lands as never}
          visible={r.hasRoad}
        />
      </Card>
    </Column>
  )
}

/** Template 0 too: a ticket this one comes after, which can be taken away, or one that waits for it. */
function TieRow(props: { row: Bound<Item>; desk: Desk }) {
  const r = props.row
  /** Touched as a row of a list, or beside the ticket, where no item comes with it. */
  const of = (field: 'open' | 'tie', run: (value: string) => unknown) => (item?: Item) => {
    const value = item ? item[field] : (untrack(() => r[field]) as unknown)
    if (typeof value === 'string' && value) void run(value)
  }
  const away = of('tie', (id) => props.desk.afterMenu(id))
  return (
    <ListRow
      testTag="tie"
      visible={r.isTie}
      title={r.heading}
      subtitle={r.text}
      padding={[2, 0]}
      onPress={of('open', (key) => props.desk.open(key))}
      leading={<Icon name={r.metIcon} size={16} tone={r.metTone} a11yLabel={r.met} />}
      trailing={
        <Row gap={4}>
          <Text role="small" tone="muted" text={r.note} />
          <IconButton testTag="tie-away" icon="x" label="Take it away" visible={r.hasTie} onPress={away} />
        </Row>
      }
    />
  )
}

/** Template 3: a heading, a thing done means, a ticket, a note, the subtasks' buttons, changes on one line. */
function Part(props: { row: Bound<Item>; desk: Desk }) {
  const r = props.row
  /** What proves it, where there is something to open. */
  const see = (item: Item) => item.link && props.desk.openLink(item.link)
  return (
    <Column gap={4}>
      <Row gap={8} padding={[14, 0, 2, 0]} visible={r.isHeading}>
        <Text role="smallStrong" text={r.heading} />
        <Text role="small" tone="muted" weight={1} visible={r.hasCount} text={r.count} />
        <Button testTag="edit-means" small kind="ghost" visible={r.canEdit} onPress={() => void props.desk.editMeans()}>
          Edit
        </Button>
      </Row>
      <Row gap={10} padding={[4, 0]} visible={r.isPoint}>
        <Column gap={2} weight={1}>
          <Checkbox
            text={r.criterion}
            checked={r.checked}
            enabled={r.free}
            onChange={itemHandler(
              (item: Item, on: boolean) => item.point && void tell(() => props.desk.meet(item.point as string, on)),
            )}
          />
          <Text role="small" tone="muted" padding={[6, 0, 6, 30]} text={r.proof} visible={r.isUnder} onPress={see} />
        </Column>
        <Text
          testTag="proof"
          role="small"
          tone="muted"
          padding={[8, 0]}
          text={r.proof}
          visible={r.hasProof}
          onPress={see}
        />
      </Row>
      <Row gap={10} padding={[4, 0]} align="start" visible={r.isCriterion}>
        <Icon name={r.metIcon} size={18} tone={r.metTone} a11yLabel={r.met} />
        <Markdown
          dense
          weight={1}
          text={r.criterion}
          onLink={itemHandler((_item: Item, href: string) => props.desk.openLink(href))}
        />
        <Text role="small" tone="muted" text={r.proof} visible={r.hasProof} />
      </Row>
      <Text role="small" tone="faint" visible={r.isNote} text={r.note} />
      <Row gap={8} visible={r.isChange}>
        <Icon name={r.icon} size={15} tone="faint" />
        <Text
          testTag="changes"
          role="small"
          tone="muted"
          weight={1}
          padding={[6, 0]}
          text={r.text}
          onPress={(item: Item) => item.run && props.desk.toggleRun(item.run)}
        />
        <Icon name={r.runIcon} size={14} tone="muted" visible={r.isRun} />
        <Ago at={r.at} visible={r.hasAt} />
      </Row>
      <ListRow
        visible={r.isRow}
        title={r.rowTitle}
        tone={r.rowTone}
        padding={[0, 0]}
        onPress={(item: Item) => item.open && props.desk.open(item.open)}
        leading={
          <Row gap={10}>
            <Swatch block={r.block} label={r.stage} />
            <Text role="idSmall" tone="muted" text={r.rowKey} />
          </Row>
        }
        trailing={<Text role="small" tone="muted" text={r.rowNote} />}
      />
      <Row gap={8} visible={r.hasButtons}>
        <Button
          testTag="all-subtasks"
          small
          kind="ghost"
          visible={r.hasAll}
          text={r.allText}
          onPress={() => props.desk.showSubtasks()}
        />
        <Button
          testTag="add-subtask"
          small
          kind="ghost"
          icon="plus"
          visible={r.hasAdd}
          onPress={() => void props.desk.addSubtask()}
        >
          Add subtask
        </Button>
      </Row>
    </Column>
  )
}

/** Template 1: a comment; a reply is indented, a long one shows its start. */
function CommentRow(props: { row: Bound<Item>; desk: Desk }) {
  const r = props.row
  return (
    <Row gap={6} align="start">
      <Icon name="corner-down-right" size={14} tone="faint" padding={[14, 0, 0, 12]} visible={r.isReply} />
      <Card gap={6} weight={1} onLongPress={(item: Item) => void props.desk.commentMenu(item)}>
        <Row gap={8}>
          <Avatar name={r.face} icon={r.icon} hue={r.hue} size={22} />
          <Text role="smallStrong" weight={1} maxLines={1} text={r.who} />
          <Ago at={r.at} visible={r.hasAt} />
          <Button small kind="ghost" visible={r.canReply} onPress={(item: Item) => props.desk.reply(item)}>
            Reply
          </Button>
        </Row>
        <Markdown
          dense
          selectable
          text={r.text}
          onLink={itemHandler((_item: Item, href: string) => props.desk.openLink(href))}
        />
        <Button
          testTag="show-more"
          small
          kind="ghost"
          visible={r.folded}
          onPress={(item: Item) => item.comment && props.desk.toggleComment(item.comment)}
        >
          Show more
        </Button>
        <Button
          testTag="show-less"
          small
          kind="ghost"
          visible={r.canFold}
          onPress={(item: Item) => item.comment && props.desk.toggleComment(item.comment)}
        >
          Show less
        </Button>
      </Card>
    </Row>
  )
}

/** A line to write to the ticket: its agent reads the comments. */
function Composer(props: { desk: Desk; room?: number }) {
  const d = () => props.desk
  const agent = () => agentOf(d().ticket()?.assignee)?.name
  return (
    <Show when={d().ticket() && !d().deleted()}>
      <Column gap={4} padding={[8, props.room ? margin(props.room) : EDGE]}>
        <Show when={d().replyTo()}>
          {(r: () => { id: string; who: string }) => (
            <Row testTag="replying" gap={8}>
              <Icon name="corner-down-right" size={14} tone="muted" />
              <Text role="small" tone="muted" weight={1}>{`Replying to ${r().who}`}</Text>
              <Button testTag="cancel-reply" small kind="ghost" onPress={() => d().cancelReply()}>
                Cancel
              </Button>
            </Row>
          )}
        </Show>
        <Row gap={8}>
          <TextField
            testTag="composer"
            ref={(node) => d().setComposer(node)}
            weight={1}
            lines={2}
            value={d().draft()}
            onChange={(value: string) => d().setDraft(value)}
            placeholder={d().replyTo() ? 'Write a reply' : agent() ? `Say something to ${agent()}` : 'Add a comment'}
          />
          <Show when={!d().sending()} fallback={<Spinner testTag="sending" />}>
            <IconButton
              testTag="send"
              icon="send"
              label={d().replyTo() ? 'Reply' : 'Comment'}
              tone="accent"
              enabled={online() && d().draft().trim().length > 0}
              onPress={() => void d().send()}
            />
          </Show>
        </Row>
      </Column>
    </Show>
  )
}

/** Done with subtasks still open: the three ways out. */
function DoneWarning(props: { desk: Desk; ticket: Ticket }) {
  const warning = () => {
    const m = meta()
    return m ? doneWarning(props.ticket, m.done, m.canceled, m.columns) : null
  }
  const doneLabel = () => statusLabel(columns(), meta()?.done ?? '')
  const closeAll = async (open: readonly Brief[]) => {
    const ok = await iii.ui.confirm({
      title: `Close ${plural(open.length, 'subtask')}?`,
      message: `They move to ${doneLabel()}. ${props.ticket.key} stays where it is.`,
      confirm: `Close ${plural(open.length, 'subtask')}`,
    })
    if (ok) await props.desk.moveAll(open, meta()?.done ?? '')
  }
  const detachAll = async (open: readonly Brief[]) => {
    const ok = await iii.ui.confirm({
      title: `Detach ${plural(open.length, 'subtask')}?`,
      message: `They stop being subtasks of ${props.ticket.key} and stay on the board as tickets of their own.`,
      confirm: `Detach ${plural(open.length, 'subtask')}`,
    })
    if (ok) await props.desk.detachAll(open)
  }
  const busy = () => !props.desk.editable()
  return (
    <Show when={warning()}>
      {(w: () => { open: Brief[]; back: { id: string; label: string } | null }) => (
        <Column gap={8}>
          <StatusPanel
            testTag="done-warning"
            variant="warn"
            headline={`${doneLabel()} with ${plural(w().open.length, 'open subtask')}`}
            detail={`${w().open.length} of its ${props.ticket.progress.total} subtasks ${w().open.length === 1 ? 'is' : 'are'} not in ${doneLabel()} yet.`}
          />
          <Row gap={6} wrap>
            <Show when={w().back}>
              {(back: () => { id: string; label: string }) => (
                <Button testTag="move-back" small enabled={!busy()} onPress={() => void props.desk.move(back().id)}>
                  {`Move back to ${back().label}`}
                </Button>
              )}
            </Show>
            <Button testTag="close-subtasks" small enabled={!busy()} onPress={() => void closeAll(w().open)}>
              Close the subtasks
            </Button>
            <Button testTag="detach-subtasks" small enabled={!busy()} onPress={() => void detachAll(w().open)}>
              Detach them
            </Button>
          </Row>
        </Column>
      )}
    </Show>
  )
}
