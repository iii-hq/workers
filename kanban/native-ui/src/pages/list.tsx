/**
 * The list: a sentence that says what it shows and changes it, what waits
 * for the person first, and on a wide screen a mark over each column that
 * filters by a touch. Several tickets can be chosen and changed at once.
 */

import {
  type Bound,
  Button,
  Checkbox,
  Column,
  createEffect,
  createList,
  createMemo,
  createRoot,
  createSignal,
  EmptyState,
  Icon,
  IconButton,
  iii,
  List,
  ListRow,
  Meter,
  type NodeRef,
  on,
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
  setPriority,
  tell,
  ticketMenu,
} from '../actions'
import type { Summary } from '../api'
import { look, opened, setLook, view } from '../choices'
import { names, personOf, rowBase, rowContext, scene, shownRows } from '../derived'
import { createFeeder } from '../feed'
import { type Filters, matches, type UpdatedWindow } from '../filters'
import { mark, plural, projectHue } from '../format'
import {
  inColumn,
  isShown,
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
import { createRowCache, sectionRow, type TicketRow } from '../rows'
import {
  agents,
  boardRows,
  complete,
  filters,
  load,
  matchContext,
  now,
  online,
  projectOf,
  readingAll,
  scope,
  setFilters,
} from '../state'
import { Ago, EDGE, Face, isWide, Priority, room, SectionTitle, Swatch, usePull } from '../ui'

// ── What is on screen ───────────────────────────────────────────────────────

const [chosen, setChosen] = createSignal<ReadonlySet<string>>(new Set())
const [picking, setPicking] = createSignal(false)
/** What is being done to the chosen ones. */
const [doing, setDoing] = createSignal<string | null>(null)
/** The ticket the keys are on. */
const [focus, setFocus] = createSignal<string | null>(null)

const show = () => showOf(look(), scene().columns)

const NONE: Summary[] = []

const listed = createRoot(() =>
  createMemo((): Summary[] => {
    // A board nobody looks at as a list isn't put in order at each event.
    if (view() !== 'list') return NONE
    const s = scene()
    const what = show()
    return ordered(
      shownRows().filter((t) => isShown(t, what, s)),
      look().by,
      s,
    )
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
  const choice = await iii.ui.actionMenu(sentence, {
    title: 'In the order of',
    actions: ORDERS.map((o) => ({
      label: o.label.charAt(0).toUpperCase() + o.label.slice(1),
      ...mark(o.id === look().by),
    })),
  })
  if (ORDERS[choice]) setLook({ by: ORDERS[choice].id })
}

const slot = (id: string) =>
  tell(() => {
    if (id === 'show') return chooseShow()
    if (id === 'who') return chooseWho()
    if (id === 'by') return chooseOrder()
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
    parts={sentenceOf(look(), filters(), scene().columns, names, !isWide())}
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
    const titled = !isWide() && look().by === 'needs'
    const ctx = { ...rowContext(chosen()), selected: at?.key ?? null, picking: picking(), titled }
    const items: (Summary | TicketRow)[] = titled ? [] : rows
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
    <Show when={complete() && !readingAll()} fallback={<Spinner testTag="list-loading" padding={32} />}>
      <EmptyState
        testTag="list-empty"
        icon={show() === 'waits' ? 'hand' : 'circle-check'}
        title={show() === 'open' ? 'Everything is done' : show() === 'waits' ? 'Nothing waits for you' : 'Nothing here'}
        description={
          show() === 'all'
            ? undefined
            : `${plural(shownRows().length, 'ticket')} ${shownRows().length === 1 ? 'is' : 'are'} not in this list.`
        }
        actions={
          <Button testTag="show-all" small onPress={() => setLook({ show: show() === 'waits' ? 'open' : 'all' })}>
            {show() === 'waits' ? 'Show what is open' : 'Show every ticket'}
          </Button>
        }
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

// ── Wide ────────────────────────────────────────────────────────────────────

/** Between the parts of a row, and of the header over them. */
const GAP = 16
const BOX = 24
const KEY = 66

/** The columns after the title, in dp: the header's and every row's. A narrow window keeps the faces without names. */
const widths = () => {
  const w = room()
  return {
    now: Math.round(Math.min(320, Math.max(200, w * 0.24))),
    who: w >= 1000 ? 168 : 40,
    names: w >= 1000,
    project: scope() === null && w >= 1200 ? 150 : 0,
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
            <Icon name="hand" size={14} tone="attention" visible={r.waits} />
            <Text role="small" tone={r.nowTone} maxLines={1} weight={1} text={r.now} />
          </Row>
          <Row gap={8} width={widths().who}>
            <Face row={r} size={22} />
            <Text role="small" tone="secondary" maxLines={1} weight={1} visible={widths().names} text={r.who} />
          </Row>
          <Row gap={6} width={widths().project} visible={widths().project > 0}>
            <Swatch block={r.square} label="" size={8} visible={r.hasProject} />
            <Text role="small" tone="muted" maxLines={1} weight={1} text={r.project} />
          </Row>
          <Row width={widths().moved}>
            <Ago at={r.at} />
          </Row>
        </Row>
      }
    />
  )
}

/** The rows a mark counts: the ones the list would show without that mark's own filter. */
const rowsBut = (part: 'who' | 'updated'): Summary[] => {
  if (part === 'who' ? !filters().assignees.length : filters().updated === 'any') return listed()
  const s = scene()
  const what = show()
  const f: Filters = part === 'who' ? { ...filters(), assignees: [] } : { ...filters(), updated: 'any' }
  const ctx = matchContext()
  return boardRows().filter((t) => isShown(t, what, s) && matches(t, f, ctx))
}

function WideHeader() {
  const hue = () => projectHue(projectOf(scope())?.color)
  const nows = createMemo(() => nowParts(shownRows(), show(), scene(), hue()))
  const whos = createMemo(() => whoParts(rowsBut('who'), personOf))
  const moves = createMemo(() => movedParts(rowsBut('updated'), now()))
  const waiting = () => listed().filter((t) => scene().waits.has(t.id)).length
  const all = () => listed().length > 0 && listed().every((t) => chosen().has(t.id))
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
            indeterminate={!all() && listed().some((t) => chosen().has(t.id))}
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
      <Row testTag="list-bar" gap={8} padding={[8, EDGE]}>
        <Show when={doing()}>
          <Spinner size={14} />
        </Show>
        <Text testTag="chosen-count" role="strong" weight={1} maxLines={1}>
          {doing() ?? (chosenRows().length ? `${chosenRows().length} chosen` : 'Choose tickets')}
        </Text>
        <Act tag="bar-move" icon="columns-2" label="Move" onPress={run('Moving', moveMany)} />
        <Act tag="bar-assign" icon="user-plus" label="Assign" onPress={run('Assigning', assign)} />
        <Act tag="bar-priority" icon="signal-high" label="Priority" onPress={run('Changing', setPriority)} />
        <Act tag="bar-label" icon="tag" label="Label" onPress={run('Labelling', addLabel)} />
        <Act tag="bar-delete" icon="trash-2" label="Delete" onPress={run('Deleting', removeMany)} />
        <IconButton testTag="bar-clear" icon="x" label="Choose none" onPress={clearChosen} />
      </Row>
    </Show>
  )
}
