/**
 * Finding one (M14): what it is made of as a map, by place and then by
 * subject, the kinds worth a look, and a search over all of it, the
 * forgotten ones too.
 */

import {
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type JsonObject,
  ListRow,
  Markdown,
  Meter,
  Page,
  Row,
  Scroll,
  Show,
  StatusDot,
  Text,
  TextField,
  Treemap,
} from '@iii-dev/native-ui'
import { bringBack } from '../actions'
import { useKept } from '../hand'
import { useLooked } from '../looking'
import { keyOf, type Memory } from '../model/api'
import { hits, inTile, inView, perBank, tiles, VIEWS, type View } from '../model/find'
import { count } from '../model/time'
import { marked } from '../model/told'
import { day, ends, heard } from '../model/words'
import { mark, memory, moment, place, places, ready, recent, unread, useGone } from '../store'
import {
  Body,
  Busy,
  drawn,
  Heading,
  Measure,
  Notice,
  Open,
  type Opened,
  openPage,
  ROWS,
  Unread,
  useHeld,
  useOpened,
  useRising,
  Waiting,
} from '../ui'
import { saysTheSame, stillGone, type Who } from '../who'
import { NOT_SAVED, unsaved } from '../writing'
import { newMemory } from './book'

/** Parts of the bar that says where they are told. */
const PARTS = 16

export function FindPage(props: { params: JsonObject }) {
  const [query, setQuery] = createSignal(typeof props.params.query === 'string' ? props.params.query : '')
  const asked = VIEWS.find((v) => v.view === props.params.view)?.view
  const [view, setView] = createSignal<View>(asked ?? 'all')
  const [bank, setBank] = createSignal(typeof props.params.bank === 'string' ? props.params.bank : '')
  /** Inside a place: its subjects, and the one picked. */
  const [inside, setInside] = createSignal(false)
  const [tile, setTile] = createSignal(typeof props.params.about === 'string' ? props.params.about : '')
  const [most, setMost] = createSignal(ROWS)
  const opened = useOpened()
  if (tile()) setInside(true)

  const looked = useLooked(query, recent)
  /** The words that what is on the page was looked for with. */
  const q = createMemo(() => looked().q)
  const searches = () => q() !== ''
  const fresh = () => {
    opened.close()
    setMost(ROWS)
  }
  const type = (text: string) => {
    fresh()
    setQuery(text)
    setInside(false)
    setTile('')
  }
  const show = (to: View) => {
    fresh()
    setView(to)
    setBank('')
    setInside(false)
    setTile('')
  }

  const having = createMemo(() => looked().found)
  const base = createMemo(() => {
    const look = view()
    if (look === 'all') return having()
    const at = moment()
    return having().filter((m) => inView(m, look, at))
  })
  const map = createMemo(() => tiles(base(), places(), inside() ? place(bank()) : null))
  const found = createMemo(() => {
    const [here, about] = [bank(), tile()]
    if (!here && !about) return base()
    const all = map()
    return base().filter((m) => (!here || m.bank === here) && (!about || inTile(m, about, all)))
  })
  const wantsGone = () => view() === 'gone' || query().trim() !== ''
  const gone = useGone(() => (wantsGone() ? places().map((p) => p.bank) : []))
  const lookedGone = useLooked(
    query,
    createMemo(() => stillGone(wantsGone() ? (gone.all() ?? []) : [])),
  )
  const left = createMemo(() => {
    const [{ q: words, found: all }, here] = [lookedGone(), bank()]
    if (words !== q() || (view() !== 'gone' && !words)) return []
    return here ? all.filter((m) => m.bank === here) : all
  })
  const some = createMemo(() => drawn(found(), most()))
  const rows = useRising(some, () => JSON.stringify([q(), view(), bank(), tile()]))
  const keys = useHeld(() => found().slice(0, rows()), opened)
  const label = () => {
    if (!looked().done) return q() === query().trim() ? `${found().length} found so far` : 'Looking…'
    if (view() === 'gone' && !searches()) return 'Not told any more'
    const n = found().length
    if (searches()) return `${n} found`
    if (tile()) return `${n} about ${map().find((t) => t.id === tile())?.label ?? tile()}`
    return bank() ? `${n} in ${place(bank()).name}` : count(n, 'memory', 'memories')
  }

  return (
    <Page
      testTag="find-page"
      title="Find a memory"
      top={
        <>
          <Notice />
          <Measure>
            <Column padding={[12, 16, 0, 16]} visible={ready()}>
              <TextField
                testTag="search"
                leadingIcon="search"
                placeholder="A word, a name, a subject"
                clearable
                imeAction="search"
                value={query()}
                onChange={type}
              />
            </Column>
          </Measure>
        </>
      }
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Body testTag="found">
          <Scroll axis="horizontal" gap={8} padding={[12, 16]} testTag="views">
            <For each={VIEWS}>
              {(v) => (
                <Chip testTag={`view:${v.view}`} selected={v.view === view()} onPress={() => show(v.view)}>
                  {v.text}
                </Chip>
              )}
            </For>
          </Scroll>
          <Show when={!searches() && view() !== 'gone' && base().length > 1}>
            <Column padding={[0, 14]}>
              <Treemap
                testTag="map"
                height={176}
                a11yLabel="What it is made of"
                items={map()}
                selected={inside() ? tile() : bank()}
                onSelect={(id: string) => {
                  fresh()
                  if (inside()) setTile(id === tile() ? '' : id)
                  else setBank(id)
                }}
                onOpen={(id: string) => {
                  if (inside()) return
                  setBank(id)
                  setInside(true)
                }}
              />
            </Column>
            <Row gap={8} align="center" padding={[8, 16, 0, 16]}>
              <Text testTag="who" role="small" tone="muted" weight={1}>
                {bank() ? place(bank()).who : 'Tap a place to see what is there, and who is told.'}
              </Text>
              <Button
                testTag="inside"
                kind="outline"
                small
                visible={bank() !== ''}
                onPress={() => {
                  fresh()
                  if (inside()) setBank('')
                  setTile('')
                  setInside((on) => !on)
                }}
              >
                {inside() ? 'All places' : 'By subject'}
              </Button>
            </Row>
          </Show>
          <Show when={searches() && base().length > 0}>
            <Where found={base()} bank={bank()} pick={(to) => setBank((now) => (now === to ? '' : to))} />
          </Show>
          <Column padding={[14, 16, 8, 16]}>
            <Heading
              testTag="label"
              text={label()}
              aside={
                view() === 'gone' && !searches() ? 'Last gone first' : found().length > 1 ? 'Last said first' : null
              }
            />
          </Column>
          <Divider />
          <For each={keys()}>{(who) => <Found id={who} query={q()} opened={opened} />}</For>
          <Row justify="center" padding={16} visible={found().length > some()}>
            <Button testTag="more" kind="ghost" small onPress={() => setMost((n) => n + ROWS)}>
              {count(found().length - some(), 'more memory', 'more memories')}
            </Button>
          </Row>
          <For each={left().slice(0, ROWS)}>{(m) => <Gone memory={m} />}</For>
          <Text role="small" tone="muted" padding={16} visible={left().length > ROWS}>
            {`${count(left().length - ROWS, 'older one', 'older ones')} not shown. Search for a word of it.`}
          </Text>
          <Text testTag="gone-error" role="small" tone="warning" padding={16} visible={wantsGone() && !!gone.error()}>
            {`Couldn’t read what it does not tell any more: ${gone.error()}`}
          </Text>
          <Unread count={wantsGone() ? Math.max(unread(), gone.beyond()) : unread()} />
          <Show
            when={
              !found().length &&
              !left().length &&
              looked().done &&
              lookedGone().done &&
              lookedGone().q === q() &&
              (!wantsGone() || gone.all() !== null)
            }
          >
            <EmptyState
              testTag="none"
              icon="search"
              title={searches() ? `Nothing about “${q()}”` : 'Nothing here'}
              description={
                searches() ? 'No memory has these words, told or forgotten.' : 'Nothing it knows is of this kind.'
              }
              actions={
                <Button
                  testTag="none-new"
                  kind="outline"
                  small
                  icon="plus"
                  onPress={() => newMemory(bank() || undefined)}
                >
                  Tell it something
                </Button>
              }
            />
          </Show>
          <Column height={20} />
        </Body>
      </Show>
    </Page>
  )
}

/** Where what was found is told, as a bar that filters. */
function Where(props: { found: readonly Memory[]; bank: string; pick: (bank: string) => void }) {
  const parts = createMemo(() => {
    const n = perBank(props.found)
    // A bar has a few parts: past them, the places with most.
    const least = [...n.values()].sort((a, b) => b - a)[PARTS - 1] ?? 0
    return places()
      .map((p) => ({ p, n: n.get(p.bank) ?? 0 }))
      .filter((x) => x.n > 0 && x.n >= least)
      .slice(0, PARTS)
  })
  const at = () => {
    const i = parts().findIndex((x) => x.p.bank === props.bank)
    return i < 0 ? null : i
  }
  return (
    <Column padding={[0, 16, 4, 16]} visible={parts().length > 1}>
      <Meter
        testTag="where"
        legend
        values={parts().map((x) => x.n)}
        labels={parts().map((x) => x.p.name)}
        hues={parts().map((x) => x.p.hue)}
        selected={at()}
        onSelect={(i: number) => props.pick(parts()[i]?.p.bank ?? '')}
      />
    </Column>
  )
}

function Found(props: { id: Who; query: string; opened: Opened }) {
  const m = useKept(() => props.id)
  return (
    <Show when={m()}>
      {(m) => {
        const toggle = () => props.opened.toggle(m())
        const meta = () =>
          [
            place(m().bank).name,
            unsaved().has(m().key) ? NOT_SAVED : heard(m(), moment()),
            m().pinned ? 'in every chat' : ends(m().until, moment()),
          ]
            .filter(Boolean)
            .join(' · ')
        return (
          <Column testTag={`row:${m().key}`}>
            <Show
              when={props.query}
              fallback={
                <ListRow
                  testTag={`text:${m().key}`}
                  hue={place(m().bank).hue}
                  title={m().text}
                  titleLines={3}
                  subtitle={meta()}
                  onPress={toggle}
                  onLongPress={() => openPage(m())}
                />
              }
            >
              <Column gap={3} padding={[11, 16]}>
                <Markdown testTag={`text:${m().key}`} text={marked(m().text, hits(props.query))} />
                <Row gap={8} align="center">
                  <StatusDot hue={place(m().bank).hue} />
                  <Text testTag={`meta:${m().key}`} role="small" tone="muted" weight={1} onPress={toggle}>
                    {meta()}
                  </Text>
                </Row>
              </Column>
            </Show>
            <Show when={props.opened.is(m())}>
              <Column padding={[0, 16, 12, 16]}>
                <Open memory={m()} opened={props.opened} all={() => openPage(m())} />
              </Column>
            </Show>
            <Divider />
          </Column>
        )
      }}
    </Show>
  )
}

function Gone(props: { memory: Memory }) {
  const m = () => props.memory
  const now = () => (m().into ? memory(keyOf(m().bank, m().into ?? '')) : null)
  const meta = () => {
    const when = day(moment(), m().gone ?? 0)
    const by = now()
    const how = m().into ? `replaced ${when}${by ? ` by “${by.text}”` : ''}` : `forgotten ${when}`
    const left = saysTheSame(by, m()) ? 'another memory says the same now' : how
    return [place(m().bank).name, unsaved().has(m().key) ? NOT_SAVED : '', left].filter(Boolean).join(' · ')
  }
  return (
    <Column testTag={`gone:${m().key}`}>
      <Row gap={12} align="center" padding={[11, 16]}>
        <Column gap={3} weight={1}>
          <Text tone="muted" onPress={() => openPage(m())}>
            {m().text}
          </Text>
          <Text role="small" tone="muted">
            {meta()}
          </Text>
        </Column>
        <Busy
          testTag={`back:${m().key}`}
          kind="outline"
          visible={!m().into}
          about={mark(m())}
          act={() => bringBack(m())}
        >
          Bring back
        </Busy>
      </Row>
      <Divider />
    </Column>
  )
}
