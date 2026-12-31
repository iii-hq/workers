/**
 * The root page: one header for every view (the project, its colour and the
 * menu of the others; the views; the search; New ticket, or New project; the
 * rest behind the ⋮) over the pulse, the board by state or the list.
 */

import {
  Button,
  createEffect,
  createMemo,
  createSignal,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  Match,
  type NodeRef,
  on,
  onCleanup,
  onMount,
  Page,
  Row,
  Show,
  StatusPanel,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import {
  chooseProject,
  findTicket,
  newMilestone,
  newProject,
  newTicket,
  openTicket,
  showProject,
  stopFinding,
  tell,
} from '../actions'
import { which } from '../boards'
import { GROUPS, restoreChoices, setGroup, setView, VIEWS, type View, view, visitView } from '../choices'
import { names, shownRows } from '../derived'
import { followDoor, forgetLost, goThere, lost } from '../door'
import { activeCount, isEmpty, withoutScope } from '../filters'
import { mark, projectHue } from '../format'
import { asRoot, keep } from '../ground'
import { header, isTwo, SIGN, unread, VIEWS_ROOM } from '../header'
import { grouping, groupings } from '../lanes'
import { milestoneWords, otherWords, whoWords } from '../look'
import { Loading, Square } from '../pieces'
import { failed, followPulse, reading, readPulse, watching } from '../pulse'
import { keyNumber } from '../rules'
import {
  boardRows,
  clearFilters,
  filtering,
  filters,
  heard,
  load,
  loadError,
  meta,
  narrowed,
  needWhole,
  online,
  projectOf,
  readAll,
  readingAll,
  remote,
  restore,
  scope,
  setFilters,
  stampVisit,
  switchBoard,
} from '../state'
import { Blank, Choice, EDGE, isWide } from '../ui'
import { asks, followAsks, readAsks, settle } from '../waiting'
import { Board, startsIn, stripShown } from './board'
import { ListBar, ListView, listKeys } from './list'
import { Pulse } from './pulse'
import { SpanPicker, TimelineView } from './timeline'

/** The tickets on screen are the ones of every project, of some, or of none. */
export const projectName = (): string => {
  const { projects: ids } = filters()
  if (!ids.length) return 'All projects'
  if (ids.length > 1) return `${ids.length} projects`
  if (gone()) return 'Project gone'
  return ids[0] ? names.project(ids[0]) : 'No project'
}

/** Why the team's board can't be used now, when it is the one on screen. */
const teamDown = () => (which() === 'team' ? (remote()?.error ?? null) : null)

/** The project kept on the device was deleted since. */
const gone = () => !!meta() && !!scope() && !projectOf(scope())

/** `params`: where a widget on Home leads (`at` in widgets/frame.tsx); none when the app is opened. */
export function RootPage(props: { params: JsonObject }) {
  const led = 'view' in props.params
  const [ready, setReady] = createSignal(false)
  const [searching, setSearching] = createSignal(false)
  let menuButton: NodeRef | undefined
  let makeButton: NodeRef | undefined

  onMount(() => {
    // The board first: some choices are kept for each.
    void restore()
      .then(restoreChoices)
      .catch(() => {})
      .then(() => goThere(props.params))
      .finally(() => setReady(true))
  })
  asRoot()
  followDoor()

  // Live only while some page of the app is on screen.
  createEffect(() => {
    if (!ready() || !iii.env.visible) return
    onCleanup(followAsks())
    onCleanup(followPulse())
    onCleanup(keep())
    onCleanup(stampVisit)
    // A tab had read a part of it; the filters that were kept need it all.
    if (untrack(() => meta() && filtering())) readAll()
  })
  // Whenever the board begins to be heard, or is heard again.
  createEffect(() => {
    if (!ready() || !heard()) return
    untrack(() => {
      void readAsks()
      void readPulse()
    })
  })
  // Another view or another project: what it shows is read as it comes on screen.
  createEffect(
    on([view, which, () => filters().projects.join('\n')], () => ready() && void readPulse(), { defer: true }),
  )
  // The list orders every ticket, so it needs them all.
  createEffect(() => ready() && needWhole('list', view() === 'list'))
  // A lane that isn't a column takes its tickets from all of them.
  createEffect(() => ready() && needWhole('lanes', view() === 'board' && grouping() !== 'state'))
  // A question whose ticket isn't here: looked for once the board or the questions change.
  createEffect(on([boardRows, asks], () => settle()))

  const shows = (name: View) => view() === name
  /** Filters that nothing on the board says: a milestone over it is marked. */
  const besides = () => !isEmpty(withoutScope(stripShown() ? { ...filters(), milestones: [] } : filters()))
  /** Every project is on screen: what is made here is another one. */
  const makesProject = () => watching() && !scope()
  /** A phone has room for one sign: it asks which when both make sense. */
  const make = async () => {
    // One lane is on screen: the new ticket starts there.
    if (!watching() || !(makesProject() || projectOf(scope()))) return newTicket(shows('board') ? startsIn() : {})
    const items = [
      { label: 'New ticket', icon: 'square-check', run: () => newTicket() },
      makesProject()
        ? { label: 'New project', icon: 'folder', run: () => newProject() }
        : { label: 'New milestone', icon: 'milestone', run: () => newMilestone(scope() as string) },
    ]
    const choice = await iii.ui.actionMenu(makeButton ?? null, {
      actions: items.map(({ label, icon }) => ({ label, icon })),
    })
    await items[choice]?.run()
  }
  /** The lanes, where the header has no room for them. */
  const chooseLanes = async () => {
    const all = GROUPS.filter((g) => groupings().includes(g.id))
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      title: 'Lanes by',
      actions: all.map((g) => ({ label: g.label, ...mark(g.id === grouping()) })),
    })
    if (all[choice]) setGroup(all[choice].id)
  }
  const more = async () => {
    const items: [string, string, () => unknown, string?][] = [
      ...(shows('board') && !header().picker
        ? [['Lanes by…', 'columns-2', chooseLanes, GROUPS.find((g) => g.id === grouping())?.label] as never]
        : []),
      ...(projectOf(scope()) ? [['New milestone', 'milestone', () => newMilestone(scope() as string)] as never] : []),
      ['Filters', 'funnel', () => iii.nav.push('filters')],
      ['Inbox', 'inbox', () => iii.nav.push('inbox')],
      ['Releases', 'rocket', () => iii.nav.push('releases')],
      ['Projects', 'folder', () => iii.nav.push('projects')],
      ['Team', 'users', () => iii.nav.push('team')],
      ['Refresh', 'refresh-cw', () => Promise.all([load(), readAsks(), readPulse()])],
    ]
    if (!isWide() ? shows('list') : makesProject()) items.unshift(['New ticket', 'plus', () => newTicket()])
    if (narrowed() && !watching()) items.push(['Clear filters', 'x', clearFilters])
    const n = activeCount(withoutScope(filters()))
    const hints: Record<string, string | undefined> = {
      Filters: n ? `${n} on` : undefined,
      Inbox: unread() ? `${unread()} new` : undefined,
    }
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon, , hint]) => ({
        label,
        icon,
        hint: hint ?? hints[label],
      })),
    })
    await tell(() => items[choice]?.[2]())
  }

  // Led by a widget, nothing until it is there: the app keeps Home on screen meanwhile.
  return (
    <Show when={ready() || !led}>
      <Page
        testTag="board"
        // The project, then the ways to look at it; what is done with them is at the end.
        leading={
          // The inner row always has a width: on an iPhone and an iPad the page's title, which this one leaves empty, takes
          // its share of what is free from a row without one, and cuts the name or the views. The outer one has none: the
          // desktop app draws a bar's child with a width at the top of the bar, and one without in the middle.
          <Row>
            <Row
              testTag="header"
              gap={8}
              width={(isTwo() ? SIGN : 0) + header().name + (header().views ? VIEWS_ROOM : 0)}
            >
              <BoardButton />
              <ProjectButton />
              <Show when={header().views}>
                <Choice tag="views-wide" of={VIEWS} now={view()} onPick={setView} />
              </Show>
            </Row>
          </Row>
        }
        actions={
          // One row: the hosts put a page's actions at the top of the bar, where the field is the taller one.
          <Row gap={4}>
            <Show when={header().picker}>
              <Row padding={[0, 8]}>
                <Show when={shows('board')} fallback={<SpanPicker />}>
                  <Lanes />
                </Show>
              </Row>
            </Show>
            <Show when={header().field}>
              <Search testTag="search" width={220} />
            </Show>
            <IconButton
              testTag="inbox-unread"
              visible={unread() > 0}
              icon="inbox"
              label={`Inbox, ${unread()} new`}
              tone="accent"
              onPress={() => void iii.nav.push('inbox')}
            />
            <IconButton
              testTag="search-toggle"
              visible={!header().field}
              icon="search"
              label={searching() ? 'Close the search' : 'Search'}
              active={searching() || !!filters().q}
              enabled={!!meta()}
              onPress={() => setSearching(!searching())}
            />
            <IconButton
              testTag="choose"
              visible={!isWide() && shows('list') && !!meta()}
              icon="square-check"
              label={listKeys.choosing() ? 'Stop choosing' : 'Choose tickets'}
              active={listKeys.choosing()}
              onPress={() => listKeys.choose()}
            />
            <Button
              testTag="new-ticket-wide"
              visible={isWide()}
              small
              kind="primary"
              icon="plus"
              enabled={online() && !!meta()}
              onPress={() => void tell(() => (makesProject() ? newProject() : newTicket()))}
            >
              {makesProject() ? 'Project' : 'Ticket'}
            </Button>
            <IconButton
              testTag="new-ticket"
              visible={!isWide() && !shows('list')}
              ref={(node) => {
                makeButton = node
              }}
              icon="plus"
              label={
                !watching() || !(makesProject() || scope())
                  ? 'New ticket'
                  : makesProject()
                    ? 'New ticket or project'
                    : 'New ticket or milestone'
              }
              enabled={online() && !!meta()}
              onPress={() => void tell(make)}
            />
            <IconButton
              testTag="board-menu"
              ref={(node) => {
                menuButton = node
              }}
              icon="ellipsis-vertical"
              label="More"
              active={narrowed() && !watching()}
              onPress={() => void more()}
            />
          </Row>
        }
        top={[
          <Show when={!header().views}>
            <Row padding={[8, EDGE, 4, EDGE]}>
              <Choice tag="views" weight={1} of={VIEWS} now={view()} onPick={setView} />
            </Row>
          </Show>,
          <Show when={searching() && !header().field}>
            <Search testTag="search" padding={[4, EDGE]} autofocus />
          </Show>,
          <Show when={shows('board') && besides() && meta()}>
            <Narrowed />
          </Show>,
          <Show when={lost()}>
            <Row testTag="lost" gap={8} padding={[6, EDGE, 2, EDGE]}>
              <Icon name="info" size={14} tone="muted" />
              <Text role="small" tone="secondary" weight={1} maxLines={2}>
                {`That ${lost()?.what} is gone. These are all the projects.`}
              </Text>
              <Button testTag="lost-seen" small kind="ghost" onPress={forgetLost}>
                OK
              </Button>
            </Row>
          </Show>,
          <Show when={watching() && !loadError() && !teamDown() ? failed() : null}>
            {(message: () => string) => (
              <StatusPanel
                testTag="pulse-error"
                variant="alert"
                headline="Couldn't read the projects"
                detail={message()}
                padding={[8, EDGE]}
                action={
                  <Button
                    testTag="pulse-retry"
                    small
                    loading={reading()}
                    enabled={online()}
                    onPress={() => void readPulse()}
                  >
                    Retry
                  </Button>
                }
              />
            )}
          </Show>,
          <Show when={teamDown() ?? loadError()}>
            {(message: () => string) => (
              <StatusPanel
                testTag="board-error"
                variant="alert"
                headline={teamDown() ? 'The team board is not available' : "Couldn't read the board"}
                detail={message()}
                padding={[8, EDGE]}
                action={
                  <Show
                    when={remote()?.code === 'NOT_A_MEMBER' && teamDown()}
                    fallback={
                      <Button testTag="board-retry" small enabled={online()} onPress={() => void load()}>
                        Retry
                      </Button>
                    }
                  >
                    <Button testTag="board-team" small onPress={() => void iii.nav.push('team')}>
                      What to do
                    </Button>
                  </Show>
                }
              />
            )}
          </Show>,
        ]}
        bottom={
          <Show when={shows('list')}>
            <ListBar />
          </Show>
        }
        shortcuts={shows('list') ? KEYS : []}
        onShortcut={(id: string) => listKeys.press(id)}
      >
        <Show
          when={!ready() || !watching()}
          fallback={
            <Show when={shows('timeline')} fallback={<Pulse />}>
              <TimelineView />
            </Show>
          }
        >
          <Tickets />
        </Show>
      </Page>
    </Show>
  )
}

/** The board or the list, or why there is nothing in it. */
function Tickets() {
  return (
    <Show
      when={meta()}
      fallback={
        <Show when={!loadError() && !teamDown()}>
          <Loading tag="board-loading" />
        </Show>
      }
    >
      <Choose>
        <Match when={!meta()?.columns.length}>
          <Blank
            tag="no-columns"
            icon="columns-2"
            title="No columns configured"
            words="Add one in the worker's configuration."
          />
        </Match>
        <Match when={!boardRows().length && !readingAll()}>
          <Nothing
            title="No ticket yet"
            words="Write the first one here, or ask an agent to put its work on the board."
          />
        </Match>
        <Match when={!shownRows().length && !readingAll() && gone()}>
          <Blank
            tag="project-gone"
            icon="folder"
            title="This project is gone"
            words="Its tickets, if they were kept, are in the other projects."
            act={{ tag: 'all-projects', label: 'Show all projects', run: () => showProject(null) }}
          />
        </Match>
        <Match when={!shownRows().length && !readingAll() && !narrowed()}>
          <Nothing
            title={`Nothing in ${projectName()} yet`}
            words="A ticket belongs to a project from its own page, or from the start."
          />
        </Match>
        <Match when={!shownRows().length && !readingAll()}>
          <Blank
            tag="no-match"
            icon="funnel"
            title="No ticket is like that"
            words={`${projectName()} has others.`}
            act={{ tag: 'clear', label: 'Clear filters', run: clearFilters }}
          />
        </Match>
        <Match when={view() === 'list'}>
          <ListView />
        </Match>
        <Match when={true}>
          <Board />
        </Match>
      </Choose>
    </Show>
  )
}

const KEYS = [
  { id: 'next', keys: 'j', label: 'Next ticket' },
  { id: 'previous', keys: 'k', label: 'Previous ticket' },
  { id: 'choose', keys: 'x', label: 'Choose the ticket' },
  { id: 'open', keys: 'enter', label: 'Open the ticket' },
]

const BOARDS = [
  { id: 'local', label: 'Board of this machine', icon: 'monitor' },
  { id: 'team', label: 'Team board', icon: 'users' },
] as const

/** Which board this is, and the way to the other: only where there are two. */
function BoardButton() {
  let anchor: NodeRef | undefined
  const board = () => BOARDS[which() === 'team' ? 1 : 0]
  const choose = async () => {
    const choice = await iii.ui.actionMenu(anchor ?? null, {
      title: 'Board',
      actions: BOARDS.map(({ id, label, icon }) => ({ label, icon, ...mark(id === which()) })),
    })
    if (BOARDS[choice]) void switchBoard(BOARDS[choice].id)
  }
  return (
    <IconButton
      testTag="board-switch"
      ref={(node) => {
        anchor = node
      }}
      visible={isTwo()}
      icon={board().icon}
      label={`${board().label}. Choose a board`}
      tone={which() === 'team' ? 'accent' : 'secondary'}
      size={36}
      onPress={() => void choose()}
    />
  )
}

/** The project on screen: its colour, its name and the menu of the others, all of it one button. */
function ProjectButton() {
  let anchor: NodeRef | undefined
  const choose = () => void tell(() => chooseProject(anchor ?? null))
  // A name that may not fit gives way to the arrows; one that does has them right after it.
  const long = () => 60 + projectName().length * 8.5 > header().name
  return (
    <Row testTag="project-row" gap={8} width={long() ? header().name : undefined}>
      <Show when={scope()} fallback={<Icon name="layers" size={16} tone="secondary" />}>
        <Square hue={projectHue(projectOf(scope())?.color)} />
      </Show>
      <Row weight={long() ? 1 : undefined}>
        <Text
          testTag="project"
          role="heading"
          maxLines={1}
          weight={long() ? 1 : undefined}
          padding={[6, 0]}
          a11yLabel={`${projectName()}. Choose a project`}
          ref={(node) => {
            anchor = node
          }}
          onPress={choose}
        >
          {projectName()}
        </Text>
        <IconButton
          testTag="project-menu"
          icon="chevrons-up-down"
          label="Choose a project"
          tone="muted"
          onPress={choose}
        />
      </Row>
    </Row>
  )
}

/** Where the person was before the words took them to the tickets that have them, in whichever field they were typed. */
let from: View | null = null

/** A word of the title, or the number of a ticket: Enter opens the one it names. */
function Search(props: { testTag: string; width?: number; padding?: [number, number]; autofocus?: boolean }) {
  const [text, setText] = createSignal(filters().q)
  let timer: number | undefined
  onCleanup(() => clearTimeout(timer))
  const say = (q: string) => {
    clearTimeout(timer)
    if (q === filters().q) return
    setFilters({ ...filters(), q })
    if (q && watching()) {
      from = view()
      visitView('list')
    } else if (!q && from && view() === 'list') {
      visitView(from)
      from = null
    }
  }
  // The filters were cleared, or changed on their own page: what was typed and not looked for yet goes with them.
  createEffect(
    on(
      filters,
      ({ q }, before) => {
        if (q === text() || (timer !== undefined && q === before?.q && narrowed())) return
        clearTimeout(timer)
        timer = undefined
        setText(q)
      },
      { defer: true },
    ),
  )
  return (
    <TextField
      testTag={props.testTag}
      width={props.width}
      padding={props.padding}
      autofocus={props.autofocus}
      value={text()}
      onChange={(value: string) => {
        setText(value)
        clearTimeout(timer)
        timer = setTimeout(() => {
          timer = undefined
          say(text())
        }, 300)
      }}
      onSubmit={() => {
        clearTimeout(timer)
        timer = undefined
        const number = text().trim().replace(/^#/, '')
        const named = boardRows().find(
          (t) => t.key.toLowerCase() === number.toLowerCase() || String(keyNumber(t.key)) === number,
        )
        const [, prefix = meta()?.prefix, n] = /^(?:([a-z][a-z0-9]*)-)?(\d+)$/i.exec(number) ?? []
        // It named a ticket: the board behind it isn't narrowed to that number.
        const found = () => {
          setText('')
          say('')
        }
        if (named) {
          found()
          return void openTicket(named.key)
        }
        say(text())
        stopFinding()
        // The board on screen may hold only its first rows: the worker knows them all.
        if (prefix && n) void findTicket(`${prefix}-${n}`.toUpperCase(), found)
      }}
      placeholder="A word or a number"
      leadingIcon="search"
      keyboard="search"
      imeAction="search"
      clearable
    />
  )
}

/** The board with filters on says which: the list's sentence does it there. */
function Narrowed() {
  const words = createMemo(() => {
    const f = filters()
    const who = f.assignees.length ? [`with ${whoWords(f, names)}`] : []
    const several = f.projects.length > 1 ? ['of several projects'] : []
    const milestone = f.milestones.length ? [`in ${milestoneWords(f, names)}`] : []
    return [...several, ...milestone, ...who, ...otherWords(f, names).map((o) => `${o.before} ${o.text}`)].join(', ')
  })
  return (
    <Row testTag="narrowed" gap={8} padding={[6, EDGE, 2, EDGE]}>
      <Icon name="funnel" size={14} tone="muted" />
      <Text role="small" tone="secondary" weight={1} maxLines={2}>
        {`Only tickets ${words()}`}
      </Text>
      <Button testTag="clear-narrowed" small kind="ghost" onPress={clearFilters}>
        Clear
      </Button>
    </Row>
  )
}

/** What the lanes are. */
const Lanes = () => (
  <Choice tag="group" of={GROUPS.filter((g) => groupings().includes(g.id))} now={grouping()} onPick={setGroup} />
)

const Nothing = (props: { title: string; words: string }) => (
  <Blank
    tag="nothing"
    icon="kanban"
    title={props.title}
    words={props.words}
    act={{ tag: 'first-ticket', label: 'New ticket', run: newTicket, makes: true }}
  />
)
