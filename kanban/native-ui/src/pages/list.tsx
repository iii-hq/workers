/**
 * The list: a sentence that says what it shows and changes it, what waits
 * for the person first, and on a wide screen a mark over each column that
 * filters by a touch. Several tickets can be chosen and changed at once.
 */

import {
  Blocks,
  type Bound,
  Button,
  Checkbox,
  Column,
  createEffect,
  createList,
  createMemo,
  createRoot,
  createSignal,
  For,
  type Hue,
  Icon,
  IconButton,
  iii,
  List,
  ListRow,
  Meter,
  type NodeRef,
  on,
  Pin,
  Row,
  Sentence,
  Show,
  Spinner,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import {
  addLabel,
  assign,
  moveMany,
  openTicket,
  removeMany,
  type Still,
  setMilestone,
  setPriority,
  tell,
  ticketMenu,
} from '../actions'
import type { Summary } from '../api'
import { look, opened, setLook, view } from '../choices'
import { names, personOf, rowBase, rowContext, scene, shownRows } from '../derived'
import { createFeeder } from '../feed'
import { type Filters, matcher, type UpdatedWindow } from '../filters'
import { mark, plural, projectHue } from '../format'
import {
  byMilestone,
  inColumn,
  isShown,
  milestoneParts,
  movedParts,
  nowParts,
  ORDERS,
  ordered,
  type Part,
  sectionsOf,
  sentenceOf,
  showOf,
  showWords,
  whoParts,
} from '../look'
import { milestoneMenu, onlyMilestone } from '../milestones'
import type { Milestone } from '../overview'
import { Loading } from '../pieces'
import { hueOfProject } from '../progress'
import { projectRow, when } from '../pulse'
import { createRowCache, milestoneRow, sectionRow, type TicketRow } from '../rows'
import {
  agents,
  boardRows,
  complete,
  filters,
  load,
  loadError,
  matchContext,
  milestones,
  now,
  online,
  projectOf,
  readingAll,
  scope,
  setFilters,
} from '../state'
import { Ago, Blank, EDGE, Face, isWide, Pins, PlanLine, Priority, room, SectionTitle, Swatch, usePull } from '../ui'

// ── What is on screen ───────────────────────────────────────────────────────

const [chosen, setChosen] = createSignal<ReadonlySet<string>>(new Set())
const [picking, setPicking] = createSignal(false)
/** What is being done to the chosen ones. */
const [doing, setDoing] = createSignal<string | null>(null)
/** The ticket the keys are on. */
const [focus, setFocus] = createSignal<string | null>(null)

const show = () => showOf(look(), scene().columns)

/** The milestones of the one project on screen. */
const places = createRoot(() => createMemo(() => milestones().filter((m) => m.project_id === scope())))
const placed = () => places().length > 0
/** The order asked for; by milestone only where there are some. */
const by = () => (look().by === 'milestone' && !placed() ? 'needs' : look().by)

const NONE: Summary[] = []

const listed = createRoot(() =>
  createMemo((): Summary[] => {
    // A board nobody looks at as a list isn't put in order at each event.
    if (view() !== 'list') return NONE
    const s = scene()
    const what = show()
    const rows = ordered(
      shownRows().filter((t) => isShown(t, what, s)),
      by(),
      s,
    )
    return by() === 'milestone' ? byMilestone(rows, places()).flatMap((m) => m.rows) : rows
  }),
)

const toggle = (id: string) => {
  const next = new Set(chosen())
  if (!next.delete(id)) next.add(id)
  setChosen(next)
}

/** The chosen tickets the list shows, in its order: moved together, they stay in it. Nothing is done to a hidden one. */
const chosenRows = createRoot(() =>
  createMemo(() => {
    const ids = chosen()
    return ids.size ? listed().filter((t) => ids.has(t.id)) : NONE
  }),
)

const clearChosen = () => {
  setChosen(new Set<string>())
  setPicking(false)
}

/** What the page around the list asks of it: the header's Choose, and the keys. */
export const listKeys = {
  choosing: picking,
  choose: () => (picking() ? clearChosen() : setPicking(true)),
  press(id: string): void {
    const rows = listed()
    if (!rows.length) return
    const at = rows.findIndex((t) => t.id === focus())
    const row = rows[at]
    if (id === 'next') setFocus(rows[Math.min(rows.length - 1, at + 1)].id)
    else if (id === 'previous') setFocus(rows[Math.max(0, at - 1)].id)
    else if (row && id === 'choose') toggle(row.id)
    else if (row && id === 'open') void openTicket(row.key)
  },
}

// ── The sentence's choices ──────────────────────────────────────────────────

let sentence: NodeRef | null = null

async function chooseMilestone(): Promise<void> {
  const list = [null, ...places().map((m) => m.id), '']
  const { milestones: now } = filters()
  const choice = await iii.ui.actionMenu(sentence, {
    title: 'In',
    actions: list.map((id) => ({
      label: id === null ? 'Any milestone' : id ? names.milestone(id) : 'No milestone',
      ...mark(id === null ? !now.length : now.includes(id)),
    })),
  })
  const id = list[choice]
  if (id !== undefined) setFilters({ ...filters(), milestones: id === null ? [] : [id] })
}

const setWho = (assignees: string[]) => setFilters({ ...filters(), assignees })

async function chooseShow(): Promise<void> {
  const { columns } = scene()
  const ids = ['open', 'waits', ...columns.map((c) => inColumn(c.id)), 'all']
  const choice = await iii.ui.actionMenu(sentence, {
    title: 'Show',
    actions: ids.map((id) => {
      const words = showWords(id, columns)
      return { label: words.charAt(0).toUpperCase() + words.slice(1), ...mark(id === show()) }
    }),
  })
  if (ids[choice]) setLook({ show: ids[choice] })
}

async function chooseWho(): Promise<void> {
  const counts = new Map<string, number>()
  for (const t of boardRows()) counts.set(t.assignee ?? '', (counts.get(t.assignee ?? '') ?? 0) + 1)
  const known = [...new Set([...agents().map((a) => a.id), ...counts.keys()])].filter((id) => id && id !== 'user')
  known.sort((a, b) => (counts.get(b) ?? 0) - (counts.get(a) ?? 0))
  const ids = [null, 'user', '', ...known.slice(0, 20)]
  const { assignees } = filters()
  const word = (id: string | null) =>
    id === null ? 'Anyone' : id === 'user' ? 'Me' : id === '' ? 'Nobody yet' : names.person(id)
  const choice = await iii.ui.actionMenu(sentence, {
    title: 'With',
    actions: ids.map((id) => ({
      label: word(id),
      ...mark(
        id === null ? !assignees.length : assignees.includes(id),
        id !== null && counts.get(id) ? String(counts.get(id)) : undefined,
      ),
    })),
  })
  const id = ids[choice]
  if (id !== undefined) setWho(id === null ? [] : [id])
}

async function chooseOrder(): Promise<void> {
  const orders = ORDERS.filter((o) => o.id !== 'milestone' || placed())
  const choice = await iii.ui.actionMenu(sentence, {
    title: 'In the order of',
    actions: orders.map((o) => ({
      label: o.label.charAt(0).toUpperCase() + o.label.slice(1),
      ...mark(o.id === by()),
    })),
  })
  if (orders[choice]) setLook({ by: orders[choice].id })
}

const slot = (id: string) =>
  tell(() => {
    if (id === 'show') return chooseShow()
    if (id === 'who') return chooseWho()
    if (id === 'by') return chooseOrder()
    if (id === 'milestone' && placed()) return chooseMilestone()
    return iii.nav.push('filters')
  })

const Says = (props: { role: 'title' | 'heading'; weight?: number; padding?: [number, number] }) => (
  <Sentence
    testTag="sentence"
    ref={(node: NodeRef) => {
      sentence = node
    }}
    role={props.role}
    weight={props.weight}
    padding={props.padding}
    parts={sentenceOf({ ...look(), by: by() }, filters(), scene().columns, names, !isWide(), placed())}
    onSelect={(id: string) => void slot(id)}
  />
)

// ── The list ────────────────────────────────────────────────────────────────

export function ListView() {
  const source = createList<TicketRow>({ key: 'key', kind: 'kind' })
  const rowOf = createRowCache()
  const feed = createFeeder()
  const titles = new Map<string, TicketRow>()
  /** A section's title: the same row while it says the same. */
  const titleOf = (...said: Parameters<typeof sectionRow>): TicketRow => {
    const [id, title, count] = said
    const had = titles.get(id)
    if (had?.heading === title && had.count === count) return had
    const row = sectionRow(...said)
    titles.set(id, row)
    return row
  }

  /** A milestone's line: the same row while the worker says the same of it. */
  const heads = new Map<string, { of: unknown[]; row: TicketRow }>()
  const headOf = (m: Milestone, hue: Hue): TicketRow => {
    const of = [m, hue, when()]
    const had = heads.get(m.id)
    if (had?.of.every((x, i) => x === of[i])) return had.row
    const row = milestoneRow(m, hue, when())
    heads.set(m.id, { of, row })
    return row
  }

  // What a filter hides, or is deleted, is no longer chosen: it doesn't come back chosen either. Looked at once what is
  // being done is done: a card on its way to a column out of the list comes back when it isn't let in.
  createEffect(() => {
    if (doing() || !complete() || readingAll()) return
    const here = new Set(listed().map((t) => t.id))
    const ids = [...untrack(chosen)]
    const kept = ids.filter((id) => here.has(id))
    if (kept.length < ids.length) setChosen(new Set(kept))
  })
  // The ticket the person comes back from is where the keys go on.
  createEffect(
    on(opened, (key) => {
      const row = listed().find((t) => t.key === key)
      if (row) setFocus(row.id)
    }),
  )
  createEffect(() => {
    const base = rowBase()
    const rows = listed()
    const at = rows.find((t) => t.id === focus())
    const titled = !isWide() && by() === 'needs'
    const ctx = { ...rowContext(chosen()), selected: at?.key ?? null, picking: picking(), titled }
    const parted = by() === 'milestone'
    const items: (Summary | TicketRow)[] = titled || parted ? [] : rows
    if (parted) {
      const told = projectRow(scope())
      for (const s of byMilestone(rows, places())) {
        const m = told?.milestones.find((x) => x.id === s.id) ?? places().find((x) => x.id === s.id)
        items.push(m ? headOf(m, hueOfProject(told)) : titleOf('none', s.title, String(s.rows.length), false))
        for (const t of s.rows) items.push(t)
      }
    }
    if (titled)
      for (const s of sectionsOf(rows, scene())) {
        items.push(titleOf(s.id, s.title, String(s.rows.length), s.waits))
        for (const t of s.rows) items.push(t)
      }
    const ids = items.map((x) => ('id' in x ? x.id : x.key))
    rowOf.prune(new Set(ids))
    feed(source, ids, (i) => {
      const x = items[i]
      return 'id' in x ? rowOf(x, ctx, base) : x
    })
  })

  const pull = usePull(() => load(true))
  const press = (item: TicketRow) => (picking() ? toggle(item.key) : void openTicket(item.ticketKey))
  const menu = (item: TicketRow) =>
    void ticketMenu(item, {
      label: chosen().has(item.key) ? 'Leave out' : 'Choose',
      icon: 'square-check',
      run: () => {
        if (!isWide()) setPicking(true)
        toggle(item.key)
      },
    })

  const empty = (
    <Show
      when={complete() && !readingAll()}
      fallback={
        // Why it isn't all here is said over it.
        <Show when={readingAll() || !loadError()}>
          <Loading tag="list-loading" />
        </Show>
      }
    >
      <Blank
        tag="list-empty"
        icon={show() === 'waits' ? 'hand' : 'circle-check'}
        title={show() === 'open' ? 'Everything is done' : show() === 'waits' ? 'Nothing waits for you' : 'Nothing here'}
        words={
          show() === 'all'
            ? undefined
            : `${plural(shownRows().length, 'ticket')} ${shownRows().length === 1 ? 'is' : 'are'} not in this list.`
        }
        act={{
          tag: 'show-all',
          label: show() === 'waits' ? 'Show what is open' : 'Show every ticket',
          run: () => setLook({ show: show() === 'waits' ? 'open' : 'all' }),
        }}
      />
    </Show>
  )

  return (
    <Show
      when={isWide()}
      fallback={
        <List
          testTag="list"
          weight={1}
          source={source}
          dividers
          refreshing={pull.refreshing}
          onRefresh={pull.onRefresh}
          contentPadding={[0, 0, 24, 0]}
          header={<Says role="heading" padding={[14, EDGE]} />}
          templates={[
            (row) => <NarrowRow row={row} onPress={press} onMenu={menu} />,
            (row) => <NarrowRow row={row} onPress={press} onMenu={menu} />,
            (row) => <SectionTitle row={row} />,
            (row) => <NarrowMilestone row={row} />,
          ]}
          empty={empty}
        />
      }
    >
      <List
        testTag="list"
        weight={1}
        source={source}
        dividers
        refreshing={pull.refreshing}
        onRefresh={pull.onRefresh}
        contentPadding={[0, 0, 24, 0]}
        header={<WideHeader />}
        templates={[
          (row) => <WideRow row={row} onPress={press} onMenu={menu} />,
          (row) => <WideRow row={row} onPress={press} onMenu={menu} />,
          (row) => <SectionTitle row={row} />,
          (row) => <WideMilestone row={row} />,
        ]}
        empty={empty}
      />
    </Show>
  )
}

interface RowProps {
  row: Bound<TicketRow>
  onPress: (item: TicketRow) => void
  onMenu: (item: TicketRow) => void
}

function NarrowRow(props: RowProps) {
  const r = props.row
  return (
    <ListRow
      title={r.title}
      titleLines={2}
      subtitle={r.under}
      subtitleTone={r.nowTone}
      selected={r.chosen}
      padding={[6, EDGE]}
      onPress={props.onPress}
      onLongPress={props.onMenu}
      leading={
        <Row gap={10}>
          <Checkbox
            text=""
            a11yLabel={r.ticketKey}
            checked={r.chosen}
            visible={r.picking}
            onChange={((item: TicketRow) => toggle(item.key)) as never}
          />
          <Face row={r} size={32} />
        </Row>
      }
      trailing={
        <Row gap={8}>
          <Priority row={r} />
          <Swatch block={r.block} label={r.stage} size={10} />
          <Ago at={r.at} />
        </Row>
      }
    />
  )
}

const pick = (item: TicketRow) => onlyMilestone(item.ticketKey)
const change = (item: TicketRow) => void milestoneMenu(item.ticketKey)

/** A milestone over its tickets: a touch keeps only them. */
const NarrowMilestone = (props: { row: Bound<TicketRow> }) => (
  <ListRow
    title={props.row.heading}
    subtitle={props.row.under}
    padding={[12, EDGE, 6, EDGE]}
    onPress={pick}
    onLongPress={change}
    leading={<Pin n={props.row.n0 as never} hue={props.row.pinHue as never} />}
    trailing={<HowIs row={props.row} />}
  />
)

const HowIs = (props: { row: Bound<TicketRow> }) => (
  <Row gap={6}>
    <Icon name={props.row.lineIcon} size={14} tone={props.row.lineTone as never} />
    <Text role="small" tone={props.row.lineTone as never} maxLines={1} text={props.row.line} />
  </Row>
)

// ── Wide ────────────────────────────────────────────────────────────────────

/** Between the parts of a row, and of the header over them. */
const GAP = 16
const BOX = 24
const KEY = 66

/** The columns after the title, in dp: the header's and every row's. A narrow window keeps the faces without names. */
const widths = () => {
  const w = room()
  return {
    now: Math.round(Math.min(320, Math.max(150, w * 0.24))),
    who: w >= 1000 ? 168 : 40,
    names: w >= 1000,
    project: scope() === null && w >= 1200 ? 150 : 0,
    /** The numbers, and the name where there is room for it. */
    milestone: !placed() ? 0 : w >= 1200 ? 168 : w >= 1000 ? 72 : 0,
    named: w >= 1200,
    moved: 56,
  }
}

function WideRow(props: RowProps) {
  const r = props.row
  return (
    <ListRow
      title={r.title}
      tone={r.titleTone}
      selected={r.selected}
      padding={[0, EDGE]}
      onPress={props.onPress}
      onLongPress={props.onMenu}
      leading={
        <Row gap={12}>
          <Row width={BOX}>
            <Checkbox
              text=""
              a11yLabel={r.ticketKey}
              checked={r.chosen}
              onChange={((item: TicketRow) => toggle(item.key)) as never}
            />
          </Row>
          <Swatch block={r.block} label={r.stage} />
          <Text role="idSmall" tone="muted" maxLines={1} width={KEY} text={r.ticketKey} />
        </Row>
      }
      trailing={
        <Row gap={GAP}>
          <Row width={16}>
            <Priority row={r} />
          </Row>
          <Row gap={6} width={widths().now}>
            <Icon name={r.nowIcon} size={14} tone={r.nowTone} visible={r.hasNowIcon} />
            <Spinner size={13} visible={r.busy} />
            <Text role="small" tone={r.nowTone} maxLines={1} weight={1} text={r.now} />
            <PlanLine row={r} height={5} width={64} />
          </Row>
          <Row gap={8} width={widths().who}>
            <Face row={r} size={22} />
            <Text role="small" tone="secondary" maxLines={1} weight={1} visible={widths().names} text={r.who} />
          </Row>
          <Row gap={6} width={widths().project} visible={widths().project > 0}>
            <Swatch block={r.square} label="" size={8} visible={r.hasProject} />
            <Text role="small" tone="muted" maxLines={1} weight={1} text={r.project} />
          </Row>
          <Row gap={7} width={widths().milestone} visible={widths().milestone > 0}>
            <Pins row={r} />
            <Text role="small" tone="muted" maxLines={1} weight={1} visible={widths().named} text={r.milestone} />
          </Row>
          <Row width={widths().moved}>
            <Ago at={r.at} />
          </Row>
        </Row>
      }
    />
  )
}

/** The same over the columns: its tickets stand under what happens now, and how it goes under who. */
function WideMilestone(props: { row: Bound<TicketRow> }) {
  const r = props.row
  const end = () => {
    const w = widths()
    return w.who + w.milestone + w.moved + GAP * (w.milestone ? 2 : 1)
  }
  return (
    <ListRow
      title={r.heading}
      padding={[14, EDGE, 0, EDGE]}
      onPress={pick}
      onLongPress={change}
      leading={
        <Row padding={[0, 0, 0, BOX + 12]}>
          <Pin n={r.n0 as never} hue={r.pinHue as never} />
        </Row>
      }
      trailing={
        <Row gap={GAP}>
          <Text role="small" tone="muted" text={r.count} />
          <Row width={widths().now}>
            <Blocks
              size="line"
              weight={1}
              hue={r.pinHue as never}
              items={r.plan}
              label={r.planWords}
              visible={r.hasPlan}
            />
          </Row>
          <Row gap={10} width={end()}>
            <HowIs row={r} />
            <Text role="small" tone="muted" maxLines={1} text={r.project} visible={widths().names} />
          </Row>
        </Row>
      }
    />
  )
}

/** The rows a mark counts: the ones the list would show without that mark's own filter. */
const rowsBut = (part: 'assignees' | 'updated' | 'milestones'): Summary[] => {
  if (part === 'updated' ? filters().updated === 'any' : !filters()[part].length) return listed()
  const s = scene()
  const what = show()
  const f: Filters = { ...filters(), ...(part === 'updated' ? { updated: 'any' } : { [part]: [] }) }
  const passes = matcher(f, matchContext())
  return boardRows().filter((t) => isShown(t, what, s) && passes(t))
}

function WideHeader() {
  const hue = () => projectHue(projectOf(scope())?.color)
  const nows = createMemo(() => nowParts(shownRows(), show(), scene(), hue()))
  const whos = createMemo(() => whoParts(rowsBut('assignees'), personOf))
  const stones = createMemo(() => milestoneParts(placed() ? rowsBut('milestones') : [], places(), hue()))
  const moves = createMemo(() => movedParts(rowsBut('updated'), now()))
  const waiting = createMemo(() => {
    const { waits } = scene()
    return waits.size ? listed().filter((t) => waits.has(t.id)).length : 0
  })
  const all = () => listed().length > 0 && chosenRows().length === listed().length
  const computer = () => iii.env.platform !== 'android' && iii.env.platform !== 'ios' && iii.env.platform !== 'ipados'
  return (
    <Column gap={14} padding={[14, 0, 8, 0]}>
      <Row gap={16} padding={[0, EDGE]}>
        <Says role="title" weight={1} />
        <Text role="small" tone="faint" visible={computer() && room() >= 1200}>
          J K move, X choose, Enter open
        </Text>
      </Row>
      {/* With nothing to divide there is nothing to say over the columns, nor to choose. */}
      <Row
        gap={12}
        padding={[0, EDGE]}
        align="end"
        testTag="list-marks"
        visible={nows().length + whos().length + moves().length > 0}
      >
        <Row width={BOX}>
          <Checkbox
            testTag="choose-all"
            text=""
            a11yLabel="Choose every ticket of the list"
            checked={all()}
            indeterminate={!all() && chosenRows().length > 0}
            onChange={(on: boolean) => setChosen(on ? new Set(listed().map((t) => t.id)) : new Set())}
          />
        </Row>
        <Column gap={2} weight={1}>
          <Text testTag="list-count" role="small" tone="secondary">
            {plural(listed().length, 'ticket')}
          </Text>
          <Text testTag="list-waits" role="small" tone="muted" visible={waiting() > 0 && show() !== 'waits'}>
            {`${waiting()} ${waiting() === 1 ? 'waits' : 'wait'} for you`}
          </Text>
        </Column>
        <Row gap={GAP}>
          <Mark
            testTag="mark-now"
            title="What happens now"
            width={widths().now}
            parts={nows()}
            on={show()}
            onPick={(id) => setLook({ show: id ?? 'open' })}
          />
          <Mark
            testTag="mark-who"
            title="Who"
            width={widths().who}
            // Under a face alone there is no room for a bar anyone could touch.
            parts={widths().names ? whos() : []}
            on={filters().assignees.length === 1 ? filters().assignees[0] : null}
            onPick={(id) => setWho(id === null ? [] : [id])}
          />
          <Show when={widths().project > 0}>
            <Text role="small" tone="secondary" width={widths().project} alignSelf="start">
              Project
            </Text>
          </Show>
          <Show when={widths().milestone > 0}>
            <Mark
              testTag="mark-milestone"
              title="Milestone"
              width={widths().milestone}
              parts={stones()}
              on={filters().milestones.length === 1 ? filters().milestones[0] : null}
              onPick={(id) => setFilters({ ...filters(), milestones: id === null ? [] : [id] })}
            />
          </Show>
          <Mark
            testTag="mark-moved"
            title="Moved"
            width={widths().moved}
            parts={moves()}
            on={filters().updated}
            onPick={(id) => setFilters({ ...filters(), updated: (id ?? 'any') as UpdatedWindow })}
          />
        </Row>
      </Row>
    </Column>
  )
}

/** A column's title and its mark: how its tickets divide. A touch keeps one part, a touch on it again keeps all. */
function Mark(props: {
  testTag: string
  title: string
  width: number
  parts: Part[]
  on: string | null
  onPick: (id: string | null) => void
}) {
  const at = () => {
    const i = props.parts.findIndex((p) => p.id === props.on)
    return i < 0 ? undefined : i
  }
  return (
    <Column gap={8} width={props.width}>
      <Text role="small" tone={at() === undefined ? 'secondary' : 'default'} maxLines={1}>
        {props.title}
      </Text>
      <Show when={props.parts.length > 0} fallback={<Row height={22} />}>
        <Meter
          testTag={props.testTag}
          thickness={22}
          values={props.parts.map((p) => p.value)}
          labels={props.parts.map((p) => p.label)}
          hues={props.parts.map((p) => p.hue) as never}
          tones={props.parts.map((p) => p.tone) as never}
          states={props.parts.map((p) => p.state ?? null)}
          selected={at()}
          onSelect={(i: number) => {
            const part = props.parts[i]
            if (part) props.onPick(i === at() ? null : part.id)
          }}
        />
      </Show>
    </Column>
  )
}

// ── What is done to the chosen ones ─────────────────────────────────────────

/** Under the list, while something is chosen. */
export function ListBar() {
  const run = (words: string, work: (rows: readonly Summary[], still: Still) => ReturnType<typeof assign>) => () =>
    void tell(async () => {
      const rows = chosenRows()
      if (!rows.length || doing()) return
      setDoing(words)
      try {
        // Only what is still chosen, and in the list, when its turn comes.
        const changed = await work(rows, (id) => chosenRows().find((t) => t.id === id))
        if (!changed) return
        // The ones that didn't take it stay chosen, to try again, and so does what was chosen since. After Back, all
        // of them.
        const left = [...chosen()].filter((id) => !changed.has(id))
        if (left.length) setChosen(new Set(left))
        else clearChosen()
      } finally {
        setDoing(null)
      }
    })
  const free = () => online() && !doing() && chosenRows().length > 0
  const wide = isWide
  /** Placed where its tickets are all of one project. */
  const rest: [label: string, icon: string, run: () => void, on?: () => boolean][] = [
    ['Milestone', 'milestone', run('Changing', setMilestone), placed],
    ['Label', 'tag', run('Labelling', addLabel)],
    ['Delete', 'trash-2', run('Deleting', removeMany)],
  ]
  let dots: NodeRef | undefined
  /** On a phone there is room for the three used most. */
  const others = () =>
    tell(async () => {
      const there = rest.filter(([, , , on]) => !on || on())
      const choice = await iii.ui.actionMenu(dots ?? null, {
        title: `${chosenRows().length} chosen`,
        actions: there.map(([label, icon]) => ({ label: `${label}…`, icon, destructive: label === 'Delete' })),
      })
      there[choice]?.[2]()
    })
  const Act = (props: { tag: string; icon: string; label: string; onPress: () => void }) => (
    <Show
      when={wide()}
      fallback={
        <IconButton
          testTag={props.tag}
          icon={props.icon}
          label={props.label}
          enabled={free()}
          onPress={props.onPress}
        />
      }
    >
      <Button testTag={props.tag} small icon={props.icon} enabled={free()} onPress={props.onPress}>
        {props.label}
      </Button>
    </Show>
  )
  return (
    <Show when={chosen().size > 0 || picking() || doing()}>
      <Row testTag="list-bar" gap={wide() ? 8 : 4} padding={[8, EDGE]}>
        <Show when={doing()}>
          <Spinner size={14} />
        </Show>
        <Text testTag="chosen-count" role="strong" weight={1} maxLines={1}>
          {doing() ?? (chosenRows().length ? `${chosenRows().length} chosen` : 'Choose tickets')}
        </Text>
        <Act tag="bar-move" icon="columns-2" label="Move" onPress={run('Moving', moveMany)} />
        <Act tag="bar-assign" icon="user-plus" label="Assign" onPress={run('Assigning', assign)} />
        <Act tag="bar-priority" icon="signal-high" label="Priority" onPress={run('Changing', setPriority)} />
        <Show
          when={wide()}
          fallback={
            <IconButton
              testTag="bar-more"
              ref={(node) => {
                dots = node
              }}
              icon="ellipsis"
              label="More to do with them"
              enabled={free()}
              onPress={() => void others()}
            />
          }
        >
          <For each={rest}>
            {([label, icon, act, on]) => (
              <Show when={!on || on()}>
                <Act tag={`bar-${label.toLowerCase()}`} icon={icon} label={label} onPress={act} />
              </Show>
            )}
          </For>
        </Show>
        <IconButton testTag="bar-clear" icon="x" label="Choose none" onPress={clearChosen} />
      </Row>
    </Show>
  )
}
