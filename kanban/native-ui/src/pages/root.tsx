/**
 * The root page: one header for every view (the project, its colour and the
 * menu of the others; Board and List; the search; New ticket; the rest behind
 * the ⋮) over the board by state or the list.
 */

import {
  Button,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  Icon,
  IconButton,
  iii,
  Match,
  type NodeRef,
  on,
  onCleanup,
  onMount,
  Page,
  Row,
  Segmented,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { chooseProject, findTicket, newTicket, openTicket, stopFinding, tell } from '../actions'
import { which } from '../boards'
import { restoreChoices, setView, type View, view } from '../choices'
import { names, shownRows } from '../derived'
import { activeCount, withoutScope } from '../filters'
import { mark, projectHue } from '../format'
import { otherWords, whoWords } from '../look'
import { keyNumber } from '../rules'
import { squareOf } from '../stages'
import {
  boardRows,
  clearFilters,
  filters,
  goLive,
  inbox,
  load,
  loadError,
  meta,
  narrowed,
  needWhole,
  online,
  projectOf,
  readingAll,
  remote,
  restore,
  scope,
  setFilters,
  setNow,
  stampVisit,
  switchBoard,
} from '../state'
import { EDGE, isRoomy, isWide, room, Swatch } from '../ui'
import { asks, followAsks, readAsks, settle } from '../waiting'
import { Board, columnOnScreen } from './board'
import { ListBar, ListView, listKeys } from './list'

const VIEWS: { id: View; label: string }[] = [
  { id: 'board', label: 'Board' },
  { id: 'list', label: 'List' },
]

/** The tickets on screen are the ones of every project, of some, or of none. */
export const projectName = (): string => {
  const { projects: ids } = filters()
  if (!ids.length) return 'All projects'
  if (ids.length > 1) return `${ids.length} projects`
  if (gone()) return 'Project gone'
  return ids[0] ? names.project(ids[0]) : 'No project'
}

const unread = () => inbox()?.unread ?? 0
/** Where this machine has a team's board next to its own. */
const isTwo = () => !!remote() || which() === 'team'
/** Why the team's board can't be used now, when it is the one on screen. */
const teamDown = () => (which() === 'team' ? (remote()?.error ?? null) : null)

/** The project kept on the device was deleted since. */
const gone = () => !!meta() && !!scope() && !projectOf(scope())

export function RootPage() {
  const [ready, setReady] = createSignal(false)
  const [searching, setSearching] = createSignal(false)
  let menuButton: NodeRef | undefined

  onMount(() => {
    // The board first: some choices are kept for each.
    void restore()
      .then(restoreChoices)
      .finally(() => setReady(true))
  })

  // Live only while some page of the app is on screen: observe, then read; visible again observes and reads again.
  createEffect(() => {
    if (!ready() || !iii.env.visible) return
    onCleanup(followAsks())
    onCleanup(goLive(readAsks))
    setNow(Date.now())
    const tick = setInterval(() => setNow(Date.now()), 60_000)
    onCleanup(() => {
      clearInterval(tick)
      stampVisit()
    })
  })

  // Back online: what the bus said meanwhile is lost; read again.
  createEffect(
    on(
      () => iii.env.online,
      (now, before) => {
        if (now && before === false && iii.env.visible && ready()) {
          void load(true)
          void readAsks()
        }
      },
    ),
  )
  // The list orders every ticket, so it needs them all.
  createEffect(() => ready() && needWhole('list', view() === 'list'))
  // A question whose ticket isn't here: looked for once the board or the questions change.
  createEffect(on([boardRows, asks], () => settle()))

  const shows = (name: View) => view() === name
  const more = async () => {
    const items: [string, string, () => unknown][] = [
      ['Filters', 'funnel', () => iii.nav.push('filters')],
      ['Inbox', 'inbox', () => iii.nav.push('inbox')],
      ['Releases', 'rocket', () => iii.nav.push('releases')],
      ['Projects', 'folder', () => iii.nav.push('projects')],
      ['Team', 'users', () => iii.nav.push('team')],
      ['Refresh', 'refresh-cw', () => Promise.all([load(), readAsks()])],
    ]
    if (!isWide() && shows('list')) items.unshift(['New ticket', 'plus', () => newTicket()])
    if (narrowed()) items.push(['Clear filters', 'x', clearFilters])
    const n = activeCount(withoutScope(filters()))
    const hints: Record<string, string | undefined> = {
      Filters: n ? `${n} on` : undefined,
      Inbox: unread() ? `${unread()} new` : undefined,
    }
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon]) => ({ label, icon, hint: hints[label] })),
    })
    await tell(() => items[choice]?.[2]())
  }

  return (
    <Page
      testTag="board"
      // The project, then the ways to look at it; what is done with them is at the end.
      leading={
        // The inner row always has a width: on an iPhone and an iPad the page's title, which this one leaves empty, takes
        // its share of what is free from a row without one, and cuts the name or the views. The outer one has none: the
        // desktop app draws a bar's child with a width at the top of the bar, and one without in the middle.
        <Row>
          <Row testTag="header" gap={8} width={nameRoom() + (isTwo() ? 44 : 0) + (isWide() ? VIEWS_ROOM : 0)}>
            <BoardButton />
            <ProjectButton />
            <Segmented
              testTag="views-wide"
              visible={isWide()}
              options={VIEWS.map((v) => v.label)}
              selected={VIEWS.findIndex((v) => shows(v.id))}
              onSelect={(i: number) => VIEWS[i] && setView(VIEWS[i].id)}
            />
          </Row>
        </Row>
      }
      actions={
        // One row: the hosts put a page's actions at the top of the bar, where the field is the taller one.
        <Row gap={4}>
          <Show when={isRoomy()}>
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
            visible={!isRoomy()}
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
            onPress={() => void newTicket()}
          >
            Ticket
          </Button>
          <IconButton
            testTag="new-ticket"
            visible={!isWide() && !shows('list')}
            icon="plus"
            label="New ticket"
            enabled={online() && !!meta()}
            // A phone shows one lane: the new ticket starts there.
            onPress={() => void newTicket(columnOnScreen())}
          />
          <IconButton
            testTag="board-menu"
            ref={(node) => {
              menuButton = node
            }}
            icon="ellipsis-vertical"
            label="More"
            active={narrowed()}
            onPress={() => void more()}
          />
        </Row>
      }
      top={[
        <Show when={!isWide()}>
          <Row padding={[8, EDGE, 4, EDGE]}>
            <Segmented
              testTag="views"
              weight={1}
              options={VIEWS.map((v) => v.label)}
              selected={VIEWS.findIndex((v) => shows(v.id))}
              onSelect={(i: number) => VIEWS[i] && setView(VIEWS[i].id)}
            />
          </Row>
        </Show>,
        <Show when={searching() && !isRoomy()}>
          <Search testTag="search" padding={[4, EDGE]} autofocus />
        </Show>,
        <Show when={shows('board') && narrowed() && meta()}>
          <Narrowed />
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
        when={meta()}
        fallback={
          <Show when={!loadError() && !teamDown()}>
            <Spinner testTag="board-loading" padding={32} />
          </Show>
        }
      >
        <Choose>
          <Match when={!meta()?.columns.length}>
            <EmptyState
              testTag="no-columns"
              icon="columns-2"
              title="No columns configured"
              description="Add one in the worker's configuration."
            />
          </Match>
          <Match when={!boardRows().length && !readingAll()}>
            <Nothing
              title="No ticket yet"
              words="Write the first one here, or ask an agent to put its work on the board."
            />
          </Match>
          <Match when={!shownRows().length && !readingAll() && gone()}>
            <EmptyState
              testTag="project-gone"
              icon="folder"
              title="This project is gone"
              description="Its tickets, if they were kept, are in the other projects."
              actions={
                <Button testTag="all-projects" small onPress={() => setFilters({ ...filters(), projects: [] })}>
                  Show all projects
                </Button>
              }
            />
          </Match>
          <Match when={!shownRows().length && !readingAll() && !narrowed()}>
            <Nothing
              title={`Nothing in ${projectName()} yet`}
              words="A ticket belongs to a project from its own page, or from the start."
            />
          </Match>
          <Match when={!shownRows().length && !readingAll()}>
            <EmptyState
              testTag="no-match"
              icon="funnel"
              title="No ticket is like that"
              description={`${projectName()} has others.`}
              actions={
                <Button testTag="clear" small onPress={clearFilters}>
                  Clear filters
                </Button>
              }
            />
          </Match>
          <Match when={shows('list')}>
            <ListView />
          </Match>
          <Match when={true}>
            <Board />
          </Match>
        </Choose>
      </Show>
    </Page>
  )
}

const KEYS = [
  { id: 'next', keys: 'j', label: 'Next ticket' },
  { id: 'previous', keys: 'k', label: 'Previous ticket' },
  { id: 'choose', keys: 'x', label: 'Choose the ticket' },
  { id: 'open', keys: 'enter', label: 'Open the ticket' },
]

/** What the header's buttons leave to the project's name: they are of a fixed size, the name is not (nor are the person's letters). */
const nameRoom = () => {
  const all = isWide() ? Math.min(360, Math.round(room() * 0.3)) : room() - 190
  return all - (isTwo() ? 44 : 0) - (!isWide() && unread() ? 44 : 0)
}
/** Room for the views after it, larger letters included. */
const VIEWS_ROOM = 170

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
    if (BOARDS[choice]) switchBoard(BOARDS[choice].id)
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
  const long = () => 60 + projectName().length * 8.5 > nameRoom()
  return (
    <Row testTag="project-row" gap={8} width={long() ? nameRoom() : undefined}>
      <Show when={scope()} fallback={<Icon name="layers" size={16} tone="secondary" />}>
        <Swatch block={squareOf(projectHue(projectOf(scope())?.color))} label="" />
      </Show>
      <Text
        testTag="project"
        role="heading"
        maxLines={1}
        weight={long() ? 1 : undefined}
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
        size={28}
        tone="muted"
        onPress={choose}
      />
    </Row>
  )
}

/** A word of the title, or the number of a ticket: Enter opens the one it names. */
function Search(props: { testTag: string; width?: number; padding?: [number, number]; autofocus?: boolean }) {
  const [text, setText] = createSignal(filters().q)
  let timer: number | undefined
  onCleanup(() => clearTimeout(timer))
  const say = (q: string) => {
    clearTimeout(timer)
    if (q !== filters().q) setFilters({ ...filters(), q })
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
    return [...several, ...who, ...otherWords(f, names).map((o) => `${o.before} ${o.text}`)].join(', ')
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

function Nothing(props: { title: string; words: string }) {
  return (
    <EmptyState
      testTag="nothing"
      icon="kanban"
      title={props.title}
      description={props.words}
      actions={
        <Button
          testTag="first-ticket"
          small
          kind="primary"
          icon="plus"
          enabled={online()}
          onPress={() => void newTicket()}
        >
          New ticket
        </Button>
      }
    />
  )
}
