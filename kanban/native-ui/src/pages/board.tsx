/**
 * The board: a lane per column, per milestone or per person, one List of
 * cards each, all in one drag group. The host arranges the lanes: one per
 * page under tabs on a phone, where what waits for the person has the first
 * tab; side by side on a wide screen, where what isn't the work (a backlog,
 * what was canceled, what has no milestone) stands folded until it is asked
 * for. Over a project's lanes stand its milestones.
 */

import {
  type Bound,
  Button,
  Card,
  Column,
  createEffect,
  createList,
  createMemo,
  createRoot,
  For,
  Icon,
  type LaneMark,
  Lanes,
  List,
  type NodeRef,
  onCleanup,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { actOn, answerCard, approve, newTicket, openTicket, sendBack, tell, ticketMenu } from '../actions'
import { dropIndex, partial } from '../board'
import { FOR_YOU, lane, setGroup, setLane, toggleFold, unfolded } from '../choices'
import { forYou, passing, rowBase, rowContext, scene } from '../derived'
import { createFeeder, firstOf } from '../feed'
import { count, projectHue, sameIds } from '../format'
import { behind, boardLanes, grouping, type Lane, laneRows, sameLanes, toMilestone, toPerson } from '../lanes'
import { onlyMilestone } from '../milestones'
import type { Milestone, ProjectRow } from '../overview'
import { MilestoneCard, ProjectRing } from '../pieces'
import { endWords, hueOfProject, milestoneHealth } from '../progress'
import { projectRow, when } from '../pulse'
import { createRowCache, type TicketRow } from '../rows'
import { blockOf, isOpen } from '../stages'
import {
  boardRows,
  complete,
  filters,
  lanes,
  load,
  loaded,
  more,
  moveTicket,
  narrowed,
  OFFLINE,
  online,
  paging,
  projectOf,
  readingAll,
  scope,
  toast,
} from '../state'
import { Ago, Blank, EDGE, Face, Going, inTurn, isWide, Pins, PlanLine, Priority, room, Swatch, usePull } from '../ui'

/** The narrowest a column is drawn: four of them fill a laptop's window. */
const LANE = 260

/** The lanes as they are drawn: on a phone what waits first, and what stands aside last. */
const drawn = createRoot(() =>
  createMemo(
    (): Lane[] => {
      const all = boardLanes()
      if (!isWide()) {
        const tabs = [...all.filter((l) => !l.aside), ...all.filter((l) => l.aside)]
        return forYou().length ? [{ id: FOR_YOU, label: 'For you', aside: false }, ...tabs] : tabs
      }
      // One that stands aside with nothing in it is no news; one brought back stays, to be put aside again.
      return all.filter((l) => !l.aside || unfolded().includes(l.id) || laneRows(l.id).length || partialLane(l.id))
    },
    [],
    { equals: sameLanes },
  ),
)

const laneOnScreen = () => drawn().find((l) => l.id === lane()) ?? drawn()[0]

/** What a new ticket starts with: what the lane on a phone's screen stands for. */
export const startsIn = (): { status?: string; milestone?: string } => {
  const id = laneOnScreen()?.id
  if (!id || id === FOR_YOU || isWide()) return {}
  return grouping() === 'state' ? { status: id } : { milestone: behind(id, 'ms') || undefined }
}

const goThrough = () => {
  const [first] = forYou()
  if (first) void openTicket(first.key)
}

export function Board() {
  return (
    <Column weight={1}>
      <Show when={stripShown()} fallback={<ForYou />}>
        <Strip />
      </Show>
      {/* By who does it there is a lane for each person with something open, so there may be none. */}
      <Show
        when={drawn().length || !loaded() || readingAll()}
        fallback={
          <Blank
            tag="no-lanes"
            icon="kanban"
            title={narrowed() ? 'None like that is open' : 'Nothing is open'}
            words="Lanes by who show only open tickets."
            act={{ tag: 'by-state', label: 'Lanes by state', run: () => setGroup('state') }}
          />
        }
      >
        <Columns lanes={drawn()} />
      </Show>
    </Column>
  )
}

/** On a wide screen without the milestones over it: how much waits, and the way through it. */
const ForYou = () => (
  <Show when={isWide() && forYou().length > 0}>
    <Row gap={8} padding={[10, EDGE, 0, EDGE]} testTag="for-you">
      <Icon name="hand" size={16} tone="attention" />
      <Text role="strong" tone="attention">{`${forYou().length} for you`}</Text>
      <Button testTag="go-through" small kind="ghost" trailingIcon="arrow-right" onPress={goThrough}>
        Go through
      </Button>
    </Row>
  </Show>
)

// ── The milestones over it ──────────────────────────────────────────────────

/** The board is of one project that has milestones, and the worker says how they go. */
export const stripShown = (): boolean => !!projectRow(scope())?.milestones.length

const RING = 184
/** Between two milestones. */
const GAP = 10
/**
 * The least a milestone has where they all share the room, and how wide each is where they don't fit. "Signed payloads"
 * beside "3 days late" is whole from 261 on; four on a tablet of 13 inches have 258 or 261, and stay in sight.
 */
const NARROW = 258
const CARD = 278
/** What the next one shows of itself beside it, on the narrowest screens too. */
const PEEK = 34

/** How the project goes and what waits, then each milestone: a touch on one keeps its tickets. */
function Strip() {
  const p = createMemo(() => projectRow(scope()) as ProjectRow)
  const ids = createMemo(() => p()?.milestones.map((m) => m.id) ?? [], [], { equals: sameIds })
  const hue = () => hueOfProject(p())
  const fits = () => isWide() && ids().length * (NARROW + GAP) - GAP <= room() - RING - EDGE * 2
  const only = () => filters().milestones
  let touched = ''
  let from = ''
  /**
   * The card it stands at: the first one picked, else the first still open. A touch on a card moves nothing, picked or let
   * go of: the next touch at that spot would be on another card.
   */
  const at = createMemo((stands: number) => {
    const all = p()?.milestones ?? []
    const picked = all.findIndex((m) => only().includes(m.id))
    const open = Math.max(
      0,
      all.findIndex((m) => m.state !== 'completed'),
    )
    const was = from
    from = `${scope()} ${open}`
    if (picked >= 0) return all[picked].id === touched ? stands : picked
    touched = ''
    return from === was ? stands : open
  }, 0)
  const card = (id: string) => {
    const m = () => p()?.milestones.find((x) => x.id === id)
    return (
      <Show when={m()}>
        <MilestoneCard
          milestone={m() as Milestone}
          hue={hue()}
          roomy={isWide()}
          brief
          weight={fits() ? 1 : undefined}
          width={fits() ? undefined : Math.min(CARD, room() - EDGE * 2 - PEEK)}
          selected={only().includes(id)}
          onPress={() => {
            touched = id
            onlyMilestone(id)
          }}
        />
      </Show>
    )
  }
  const each = () => <For each={ids()}>{card}</For>
  return (
    <Show when={p()}>
      <Row testTag="strip" gap={GAP} padding={[isWide() ? 12 : 8, EDGE, isWide() ? 10 : 2, EDGE]}>
        <Show when={isWide()}>
          <Row gap={12} width={RING - GAP}>
            <ProjectRing project={p()} size={72} detail={false} />
            <Column gap={0} weight={1}>
              <Show
                when={forYou().length}
                fallback={
                  <Text role="small" tone="secondary">
                    {narrowed() ? 'None of these waits for you' : 'Nothing waits for you'}
                  </Text>
                }
              >
                <Text
                  testTag="for-you"
                  role="strong"
                  tone="attention"
                  padding={[8, 0, 4, 0]}
                  onPress={goThrough}
                >{`${forYou().length} for you`}</Text>
                <Text testTag="go-through" role="small" tone="secondary" padding={[2, 0, 10, 0]} onPress={goThrough}>
                  Go through →
                </Text>
              </Show>
            </Column>
          </Row>
        </Show>
        <Show
          when={fits()}
          fallback={
            <Scroll testTag="strip-scroll" weight={1} axis="horizontal" snap="start" gap={GAP} at={at()}>
              {each()}
            </Scroll>
          }
        >
          {each()}
        </Show>
      </Row>
    </Show>
  )
}

// ── The lanes ───────────────────────────────────────────────────────────────

const laneOf = (id: string) => lanes().find((l) => l.id === id)
const partialLane = (id: string) => {
  const l = laneOf(id)
  return !!l && partial(l)
}

/** How many a lane has: of those on screen, when a project or a filter narrows it. */
function shownOf(id: string, rows = laneRows(id)): string {
  const l = laneOf(id)
  return !l || (complete() && (narrowed() || scope() !== null)) ? count(rows.length) : count(l.total)
}

/** The milestone a lane is of, as the worker tells it. */
const milestoneIn = (id: string) => {
  const m = behind(id, 'ms')
  return m ? projectRow(scope())?.milestones.find((x) => x.id === m) : undefined
}

/** How many, and after them when a milestone is due, or how late it is. */
function countOf(id: string): string {
  const n = shownOf(id)
  const m = milestoneIn(id)
  if (!m || !isWide()) return n
  const { text, tone } = milestoneHealth(m, when())
  return tone === 'attention' ? `${n}, ${text}` : m.due === null ? n : `${n}, due ${endWords(when(), m.due)}`
}

function markOf(id: string): LaneMark | null {
  if (id === FOR_YOU) return { icon: 'hand', tone: 'attention' }
  const who = behind(id, 'who')
  if (who !== null) return { icon: who === 'user' ? 'user-round' : who ? 'bot' : 'circle-dashed' }
  if (behind(id, 'ms') !== null) {
    const m = milestoneIn(id)
    const health = m && milestoneHealth(m, when())
    return health
      ? { icon: health.icon, tone: health.tone }
      : { icon: m === undefined && id === 'ms:' ? 'circle-dashed' : 'milestone' }
  }
  return blockOf(scene().stages.get(id), projectHue(projectOf(scope())?.color))[0]
}

function Columns(props: { lanes: readonly Lane[] }) {
  const sources = new Map<string, ReturnType<typeof createList<TicketRow>>>()
  const sourceOf = (id: string) => {
    let source = sources.get(id)
    if (!source) {
      source = createList<TicketRow>({ key: 'key', kind: 'kind' })
      sources.set(id, source)
    }
    return source
  }
  /** List node → its lane: the source of a drop. */
  const listLane = new Map<NodeRef, string>()

  const index = () => {
    const at = props.lanes.findIndex((l) => l.id === lane())
    return at < 0 ? 0 : at
  }

  /** A ticket of two milestones is a card in each, and each says the other one. */
  const caches = new Map<string, ReturnType<typeof createRowCache>>()
  const cacheOf = (id: string) => {
    const cache = caches.get(id) ?? createRowCache()
    caches.set(id, cache)
    return cache
  }
  const feed = createFeeder()
  // The cards of each lane follow the lanes, the filters and what a card looks up; only what changed travels.
  createEffect(() => {
    const base = rowBase()
    const ctx = { ...rowContext(), acts: !isWide() }
    const elsewhere = grouping() !== 'state'
    const first = firstOf(
      props.lanes.map((l) => laneRows(l.id).length),
      isWide() ? undefined : untrack(index),
    )
    props.lanes.forEach(({ id }, n) => {
      const rows = laneRows(id)
      const rowOf = cacheOf(id)
      const its = elsewhere && id !== FOR_YOU ? { ...ctx, under: { milestone: behind(id, 'ms') } } : ctx
      const ids = rows.map((t) => t.id)
      rowOf.prune(new Set(ids))
      feed(sourceOf(id), ids, (i) => rowOf(rows[i], its, base), first[n])
    })
  })

  const drop = (to: string) => (key: string | number, at: number, source: NodeRef | null) => {
    const id = String(key)
    const from = source ? listLane.get(source) : undefined
    const row = boardRows().find((r) => r.id === id)
    if (!row || from === undefined) return
    if (!online()) return toast(OFFLINE, 'error')
    const by = grouping()
    if (by !== 'state') {
      const kind = by === 'who' ? 'who' : 'ms'
      const [was, next] = [behind(from, kind), behind(to, kind)]
      if (was === null || next === null || was === next) return
      return void tell(() => (by === 'who' ? toPerson(row, next) : toMilestone(row, was, next)))
    }
    const target = laneOf(to)
    if (!target) return
    // Dropped on a folded lane, it goes to its end: past the cards that are here, where the worker has it.
    if (folded(to)) return void (row.status !== to && moveTicket(id, to))
    // The cards the lane shows, all of them: the host may hold only the first ones while a big lane is fed.
    const visible = laneRows(to).map((r) => r.id)
    const where = dropIndex(target.rows, visible, Number.isFinite(at) ? Math.max(0, Math.floor(at)) : 0, id)
    // Dropped where it already is: nothing to write.
    if (row.status === to && target.rows.findIndex((r) => r.id === id) === where) return
    void moveTicket(id, to, where)
  }

  const open = (item: TicketRow) => void openTicket(item.ticketKey)
  const menu = (item: TicketRow) => void ticketMenu(item)
  const pull = usePull(() => load(true))
  const asides = () => new Set(props.lanes.filter((l) => l.aside).map((l) => l.id))
  const folded = (id: string) => isWide() && asides().has(id) && !unfolded().includes(id)

  return (
    <Lanes
      testTag="lanes"
      weight={1}
      // Side by side, the first one begins where the header does.
      padding={isWide() ? [0, 10] : undefined}
      laneWidth={LANE}
      titles={props.lanes.map((l) => l.label)}
      counts={props.lanes.map((l) => countOf(l.id))}
      marks={props.lanes.map((l) => markOf(l.id))}
      folded={props.lanes.map((l) => folded(l.id))}
      selected={index()}
      onSelect={(i: number) => {
        const l = props.lanes[i]
        if (!l) return
        setLane(l.id)
        if (folded(l.id)) toggleFold(l.id)
      }}
    >
      <For each={props.lanes}>
        {(column) => {
          const mine = column.id === FOR_YOU
          // A lane that goes takes its list and source with it.
          let node: NodeRef | undefined
          onCleanup(() => {
            if (node) listLane.delete(node)
            sources.delete(column.id)
            caches.delete(column.id)
          })
          const here = inTurn(untrack(() => props.lanes[index()]?.id === column.id))
          return (
            <Show when={here()} fallback={<Column />}>
              <List
                testTag={`lane:${column.id}`}
                ref={(list) => {
                  node = list
                  listLane.set(list, column.id)
                }}
                weight={1}
                source={sourceOf(column.id)}
                // What waits is in the order it was asked: nothing is dropped there, nor put higher.
                dragGroup={mine ? undefined : 'board'}
                gap={8}
                contentPadding={isWide() ? [6, 6, 16, 6] : [10, EDGE, 16, EDGE]}
                refreshing={pull.refreshing}
                onRefresh={pull.onRefresh}
                onEndReached={() => {
                  if (!complete() && !readingAll() && laneOf(column.id)) void more(column.id)
                }}
                onDrop={mine ? undefined : drop(column.id)}
                templates={[
                  (row) => <TicketCard row={row} onOpen={open} onMenu={menu} />,
                  (row) => <AskCard row={row} onOpen={open} onMenu={menu} />,
                ]}
                header={
                  <Show when={isWide() && column.aside}>
                    <Row padding={[0, 0, 6, 0]}>
                      <Button
                        testTag={`fold:${column.id}`}
                        small
                        kind="ghost"
                        icon="minimize-2"
                        a11yLabel={`Fold ${column.label}`}
                        onPress={() => toggleFold(column.id)}
                      >
                        Fold
                      </Button>
                    </Row>
                  </Show>
                }
                empty={<EmptyLane lane={column} />}
                footer={
                  <Show when={!readingAll() && partialLane(column.id)}>
                    <Column gap={6} padding={12} align="center">
                      <Text role="small" tone="muted">
                        {`Showing ${laneOf(column.id)?.rows.length ?? 0} of ${laneOf(column.id)?.total ?? 0}`}
                      </Text>
                      <Button
                        small
                        testTag={`more:${column.id}`}
                        loading={paging().has(column.id)}
                        enabled={online()}
                        onPress={() => void more(column.id)}
                      >
                        Load more
                      </Button>
                    </Column>
                  </Show>
                }
              />
            </Show>
          )
        }}
      </For>
    </Lanes>
  )
}

/** Nothing is open in any column, whatever the lanes are of, by their counts (a long one may not be read to its end). */
const allDone = () => {
  const { columns, stages } = scene()
  return columns.every((c) => !isOpen(stages.get(c.id)) || shownOf(c.id, passing().get(c.id) ?? []) === '0')
}

function EmptyLane(props: { lane: Lane }) {
  return (
    <Show when={loaded() && !readingAll() && !laneRows(props.lane.id).length} fallback={<Spinner padding={24} />}>
      <Show
        when={!isWide()}
        fallback={
          <Text role="small" tone="faint" align="center" padding={[14, 12]}>
            {narrowed() ? 'None like that' : 'Nothing here'}
          </Text>
        }
      >
        <Blank
          tag="empty-lane"
          icon="kanban"
          title={narrowed() ? `None like that in ${props.lane.label}` : `Nothing in ${props.lane.label}`}
          words={!narrowed() && allDone() ? 'Every ticket here is done.' : undefined}
          act={
            narrowed()
              ? undefined
              : { tag: 'first-here', label: 'New ticket', run: () => newTicket(startsIn()), makes: true }
          }
        />
      </Show>
    </Show>
  )
}

interface CardProps {
  row: Bound<TicketRow>
  onOpen: (item: TicketRow) => void
  onMenu: (item: TicketRow) => void
}

/** The key, whose it is when the board shows several projects, its milestones, what is above the rest, who it is with. */
function CardFoot(props: { row: Bound<TicketRow> }) {
  const r = props.row
  return (
    <Row gap={8}>
      <Text role="idSmall" tone="muted" text={r.ticketKey} />
      <Pins row={r} />
      <Text role="small" tone="muted" maxLines={1} text={r.state} visible={r.hasState} />
      <Row gap={5} weight={1}>
        <Swatch block={r.square} label="" size={8} visible={r.hasProject} />
        <Text role="small" tone="muted" maxLines={1} weight={1} text={r.project} visible={r.hasProject} />
      </Row>
      <StatusDot tone="ink" size={7} a11yLabel="Changed since you were here" visible={r.changed} />
      <Text role="small" tone="muted" text={r.subs} a11yLabel="Subtasks done" visible={r.hasSubs} />
      <Priority row={r} />
      <Face row={r} size={22} />
    </Row>
  )
}

function TicketCard(props: CardProps) {
  const r = props.row
  return (
    <Card selected={r.selected} gap={7} padding={12} onPress={props.onOpen} onLongPress={props.onMenu}>
      <Text role="strong" maxLines={3} tone={r.titleTone} text={r.title} />
      <Row gap={6} visible={r.hasLine}>
        <Going row={r} />
        <Text role="small" tone={r.lineTone} maxLines={1} weight={1} text={r.line} />
        <Ago at={r.at} visible={r.hasAt} />
      </Row>
      <PlanLine row={r} height={5} />
      <Row gap={8} visible={r.acts}>
        <Button
          testTag="approve"
          small
          weight={1}
          kind="primary"
          onPress={(item: TicketRow) => void actOn(item, approve)}
        >
          Approve
        </Button>
        <Button testTag="send-back" small weight={1} onPress={(item: TicketRow) => void actOn(item, sendBack)}>
          Send it back
        </Button>
      </Row>
      <CardFoot row={r} />
    </Card>
  )
}

/** A ticket whose agent waits: the question, and its answers where they fit. */
function AskCard(props: CardProps) {
  const r = props.row
  return (
    <Card tone="attention" gap={9} padding={12} onPress={props.onOpen} onLongPress={props.onMenu}>
      <Text role="strong" maxLines={3} text={r.title} />
      <Row gap={6}>
        <Icon name="hand" size={14} tone="attention" />
        <Text role="small" tone="attention" maxLines={3} weight={1} text={r.line} />
        <Ago at={r.at} visible={r.hasAt} />
      </Row>
      <Row gap={6}>
        <Button
          testTag="answer-0"
          small
          weight={1}
          text={r.a0}
          kind={r.k0}
          loading={r.l0}
          enabled={r.free}
          visible={r.hasA0}
          onPress={(item: TicketRow) => answerCard(item, 0)}
        />
        <Button
          testTag="answer-1"
          small
          weight={1}
          text={r.a1}
          kind={r.k1}
          loading={r.l1}
          enabled={r.free}
          visible={r.hasA1}
          onPress={(item: TicketRow) => answerCard(item, 1)}
        />
        <Button
          testTag="answer-2"
          small
          weight={1}
          text={r.a2}
          kind={r.k2}
          loading={r.l2}
          enabled={r.free}
          visible={r.hasA2}
          onPress={(item: TicketRow) => answerCard(item, 2)}
        />
        <Button testTag="answer" small kind="primary" visible={r.opens} onPress={props.onOpen}>
          Answer
        </Button>
      </Row>
      <CardFoot row={r} />
    </Card>
  )
}
