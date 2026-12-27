/** The first page: does anything need me now. On a wide window, the problems beside the one picked (N18) and the day as lanes (N19). */

import {
  Column,
  createEffect,
  createMemo,
  createSignal,
  IconButton,
  iii,
  type JSX,
  type NodeRef,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { type Problem, readProblems } from '../model/api'
import { RANGES, type Range } from '../model/lanes'
import { isOpen } from '../model/problems'
import { headerDay, why } from '../model/words'
import { call, cardFor, cards, clock, done, FN, load, now, reading, view } from '../store'
import { isWide, Notice, Waiting, zoneLine } from '../ui'
import { Lanes, range, setRange } from './day'
import { Desk, hold, step } from './desk'
import { Quiet } from './quiet'
import { type Asked, Found, Today } from './today'

/** Nothing open fails or came back, nothing needs a person, and nothing was just done here that they may take back. */
export const isQuiet = (): boolean =>
  !view().needs.length && !view().looking.length && !view().restless.length && !done().length

/** What the person types, and the problems that say it: the ones here at once, then the worker's answer. */
export function useSearch() {
  const [searching, setSearching] = createSignal(false)
  const [query, setQuery] = createSignal('')
  const [answer, setAnswer] = createSignal<{ query: string; problems: Problem[]; total: number; error: string } | null>(
    null,
  )
  const words = createMemo(() => (searching() ? query().trim().toLowerCase() : ''))
  createEffect(() => {
    const q = words()
    if (q.length < 2) return
    let live = true
    // It looks in the whole message too, and in what is not listed here.
    const timer = setTimeout(() => {
      call(FN.list, {
        search: q,
        status: ['new', 'investigating', 'diagnosed', 'regressed', 'ignored', 'resolved'],
        limit: 50,
      }).then(
        (raw) => live && setAnswer({ query: q, error: '', ...readProblems(raw) }),
        (e: unknown) => live && setAnswer({ query: q, error: why(e), problems: [], total: 0 }),
      )
    }, 250)
    onCleanup(() => {
      live = false
      clearTimeout(timer)
    })
  })
  const found = createMemo(() => {
    const q = words()
    if (!q) return cards().filter((c) => isOpen(c.problem))
    const here = cards().filter((c) =>
      [c.problem.title, c.problem.worker, c.problem.fn ?? ''].join(' ').toLowerCase().includes(q),
    )
    const said = answer()?.query === q ? (answer()?.problems ?? []) : []
    const known = new Set(here.map((c) => c.problem.id))
    const byId = new Map(cards().map((c) => [c.problem.id, c]))
    return [...here, ...said.filter((p) => !known.has(p.id)).map((p) => byId.get(p.id) ?? untrack(() => cardFor(p)))]
  })
  const asked = (): Asked => {
    const q = words()
    const said = answer()?.query === q ? answer() : null
    return {
      words: q,
      state: !q ? 'done' : q.length < 2 ? 'few' : !said ? 'asking' : said.error ? 'failed' : 'done',
      error: said?.error ?? '',
      more: said ? Math.max(0, said.total - said.problems.length) : 0,
    }
  }
  /** A field that is always there: what is in it is the search. */
  const type = (text: string) => {
    setSearching(text !== '')
    setQuery(text)
  }
  const toggle = () => {
    setSearching((on) => !on)
    setQuery('')
  }
  const Field = () => (
    <TextField
      testTag="query"
      padding={[8, 16]}
      value={query()}
      onChange={setQuery}
      placeholder="What it said, a function or a worker"
      leadingIcon="search"
      keyboard="search"
      clearable
      autofocus
    />
  )
  return { searching, toggle, words, found, asked, query, type, Field }
}

const subtitle = () => (reading() ? `${headerDay(clock(), now())} · ${zoneLine(clock())}` : null)

export function RootPage() {
  return (
    <Show when={isWide()} fallback={<Narrow />}>
      <Wide />
    </Show>
  )
}

/** Problems beside the one picked, or the day in lanes. Kept while the app runs. */
const [lanes, setLanes] = createSignal(false)

const KEYS = [
  { id: 'next', keys: 'j', label: 'The next problem' },
  { id: 'before', keys: 'k', label: 'The problem before' },
  { id: 'lanes', keys: 'l', label: 'The problems or the day in lanes' },
]

function Wide() {
  const search = useSearch()
  const found = () => (search.searching() && search.words() ? search.found() : null)
  const swap = (to: boolean) => {
    if (to) hold()
    setLanes(to)
  }
  const actions = (): JSX.Element => (
    <Row gap={8} align="center">
      <Show
        when={lanes()}
        fallback={
          <TextField
            testTag="query"
            width={280}
            value={search.query()}
            onChange={search.type}
            placeholder="What it said, a function, a worker"
            leadingIcon="search"
            keyboard="search"
            clearable
          />
        }
      >
        <Segmented
          testTag="range"
          compact
          options={[...RANGES]}
          selected={range()}
          onSelect={(i: number) => setRange(i as Range)}
        />
      </Show>
      <Segmented
        testTag="mode"
        compact
        options={['Problems', 'Lanes']}
        selected={lanes() ? 1 : 0}
        onSelect={(i: number) => swap(i === 1)}
      />
      <IconButton
        testTag="watches-it"
        icon="eye"
        label="What it watches"
        onPress={() => void iii.nav.push('quiet', { watches: true })}
      />
    </Row>
  )
  return (
    <Page
      testTag="sentinel"
      title="Sentinel"
      subtitle={subtitle()}
      actions={actions()}
      top={<Notice />}
      shortcuts={KEYS}
      onShortcut={(id: string) => {
        if (id === 'lanes') swap(!lanes())
        else if (!lanes()) step(found(), id === 'next' ? 1 : -1)
      }}
    >
      <Show when={reading()} fallback={<Waiting what="the problems" />}>
        <Show when={lanes()} fallback={<Desk found={found()} asked={search.asked()} />}>
          <Lanes />
        </Show>
      </Show>
    </Page>
  )
}

function Narrow() {
  const search = useSearch()
  let menuButton: NodeRef | undefined
  const menu = async () => {
    const items: [string, string, () => unknown][] = [
      ['See the day as lanes', 'chart-no-axes-column-increasing', () => iii.nav.push('day')],
      ['Silenced', 'bell', () => iii.nav.push('quiet')],
      ['What it watches', 'eye', () => iii.nav.push('quiet', { watches: true })],
    ]
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[choice]?.[2]()
  }
  const actions = (): JSX.Element => [
    <Show when={!!reading() && isQuiet()}>
      <IconButton
        testTag="last-day"
        icon="history"
        label="The last 24 hours"
        onPress={() => void iii.nav.push('today')}
      />
    </Show>,
    <IconButton
      testTag="search"
      icon="search"
      label="Search"
      active={search.searching()}
      enabled={!!reading()}
      onPress={search.toggle}
    />,
    <IconButton
      testTag="menu"
      ref={(node) => {
        menuButton = node
      }}
      icon="ellipsis-vertical"
      label="More"
      onPress={() => void menu()}
    />,
  ]
  return (
    <Page
      testTag="sentinel"
      title="Sentinel"
      subtitle={subtitle()}
      actions={actions()}
      top={
        <Column>
          <Notice />
          <Show when={search.searching()}>
            <search.Field />
          </Show>
        </Column>
      }
    >
      <Show when={reading()} fallback={<Waiting what="the problems" />}>
        <Scroll weight={1} onRefresh={() => void load()}>
          <Show when={!search.searching()} fallback={<Found cards={search.found()} asked={search.asked()} />}>
            <Show when={!isQuiet()} fallback={<Quiet />}>
              <Today />
            </Show>
          </Show>
        </Scroll>
      </Show>
    </Page>
  )
}

/** The last 24 hours, also while nothing needs a person. */
export function TodayPage() {
  return (
    <Page testTag="today-page" title="The last 24 hours" subtitle={subtitle()} top={<Notice />}>
      <Show when={reading()} fallback={<Waiting what="the problems" />}>
        <Scroll weight={1} onRefresh={() => void load()}>
          <Today />
        </Scroll>
      </Show>
    </Page>
  )
}
