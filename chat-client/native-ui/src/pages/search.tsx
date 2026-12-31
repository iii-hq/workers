/**
 * Messages, files and people, in what this machine has. The words stand in the field and the filters beside it, as
 * chips; typed ones become chips, too. All of it goes to the worker as one line of text.
 */
import {
  Avatar,
  Button,
  batch,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  For,
  type IconName,
  iii,
  List,
  ListRow,
  on,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Sheet,
  Show,
  Text,
  TextField,
  TimePicker,
  Timestamp,
} from '@iii-dev/native-ui'
import {
  asChip,
  begunNames,
  CHIP_NAMES,
  CHIPS,
  type Chip as ChipOf,
  chipLabel,
  DAYS,
  goTo,
  HAS,
  isOf,
  looked,
  mayGoOn,
  nothing,
  peopleFor,
  placesFor,
  remembered,
  snippet,
  standing,
  without,
} from '../../../ui/src/query'
import { place as placeOf } from '../../../ui/src/telling'
import type { Conversation, Filter, Hit, Hits, Person, Sent, SentItem } from '../api'
import { openConversation, showAt } from '../links'
import { lineOf, named } from '../names'
import { More, NoRows, paged } from '../paged'
import { LEAD, Section } from '../parts'
import { type SentLine, SentRow, sentKey, sentLine } from '../sent'
import { conversations, me, openWith, outside, people, status } from '../state'
import { place } from '../when'

/** Kept while the app runs, for this team: nothing of it is written on the device. */
const [last, setLast] = createSignal<{ team: string; queries: readonly string[] }>({ team: '', queries: [] })

const TABS = ['Messages', 'Files', 'People'] as const
const many = (label: string, count: number | null | undefined) =>
  count ? `${label} ${count > 99 ? '99+' : count}` : label

/** 0: a message, 1: a file or a link, 2: a person. */
interface Found extends SentLine {
  kind: 0 | 1 | 2
  who: string
}

const NONE: Found = {
  key: '',
  kind: 0,
  title: '',
  subtitle: '',
  who: '',
  at: 0,
  icon: 'file',
  picture: null,
  hasPicture: false,
  hasTile: false,
}

/** The words around what was found. A message found by the name of a file begins with it. */
function said({ message: m }: Hit, words: readonly string[]): string {
  const names = m.files.map((f) => f.name).filter((name) => snippet(name, words).some((p) => p.marked))
  const text = m.text ? [...names, named(m.text)].join(' · ') : lineOf(m)
  return snippet(text, words)
    .map((p) => p.text)
    .join('')
}

const glyphOf = (c: Conversation): { who: string; icon: IconName | null; shape: 'circle' | 'rounded' } => {
  const alone = c.kind === 'direct' && c.people.length <= 2
  return {
    who: alone ? c.title : '',
    icon: alone ? null : c.kind === 'direct' ? 'users' : c.kind === 'private' ? 'lock' : 'hash',
    shape: c.kind === 'direct' ? 'circle' : 'rounded',
  }
}

export function SearchPage() {
  const [words, setWords] = createSignal('')
  const [chosen, setChosen] = createSignal<readonly string[]>([])
  const [tab, setTab] = createSignal(0)
  const [choosing, setChoosing] = createSignal<ChipOf | null>(null)
  /** What is asked, a moment after the last letter. The chips come first: open quotes in the words do not touch them. */
  const [query, setQuery] = createSignal('')
  const whole = () => [...chosen(), words().trim()].filter(Boolean).join(' ')
  let wait: ReturnType<typeof setTimeout> | undefined
  const ask = () => {
    clearTimeout(wait)
    setQuery(whole())
  }
  const type = (text: string) => {
    setWords(text)
    clearTimeout(wait)
    wait = setTimeout(ask, 200)
  }
  onCleanup(() => clearTimeout(wait))

  const payload = () => (query() ? { query: query(), ...place() } : null)
  const messages = paged<Hit, Hits>('message::search', payload, (a) => a.hits, 30)
  const files = paged<SentItem, Sent>('file::list', payload, (a) => a.files, 30)
  const filters = createMemo(() => standing(whole(), messages.first()?.filters ?? []))
  const bareWords = createMemo(() => without(whole(), filters()))

  /** One of a few words, and it is written: nothing can follow that makes it another. */
  const isWhole = (f: Filter) => HAS.some((h) => h.filter === f.text.toLowerCase())
  // A filter that was typed becomes a chip once the next word begins.
  createEffect(
    on(messages.first, (answer) => {
      if (!answer) return
      const typed = standing(words(), answer.filters).filter(
        (f) => !f.problem && (f.end < words().length ? !mayGoOn(f, words().slice(f.end), people()) : isWhole(f)),
      )
      if (typed.length === 0) return
      batch(() => {
        const rest = without(words(), typed)
        setChosen((all) => [...new Set([...all, ...typed.map(asChip)])])
        setWords(rest && /\s$/.test(words()) ? `${rest} ` : rest)
        ask()
      })
    }),
  )
  const choose = (filter: string) => {
    batch(() => {
      setChosen((all) => [...new Set([...all, filter])])
      setChoosing(null)
      ask()
    })
  }
  const drop = (some: readonly Filter[]) =>
    batch(() => {
      const texts = some.map((f) => f.text)
      const typed = standing(words(), some)
      setChosen((all) => all.filter((one) => !texts.includes(one)))
      setWords(without(words(), typed))
      ask()
    })

  const team = () => status()?.team?.id ?? ''
  const queries = () => (last().team === team() ? last().queries : [])
  const keep = () => setLast({ team: team(), queries: remembered(queries(), whole()) })

  const list = createList<Found>({ key: 'key', kind: 'kind' })
  const marks = () => looked(bareWords())
  const persons = () => (tab() === 2 ? peopleFor(people(), bareWords()).filter((p) => p.active) : [])
  createEffect(() => {
    if (tab() === 1) return list.set((files.items() ?? []).map((it) => ({ ...NONE, ...sentLine(it), kind: 1 })))
    if (tab() === 2) {
      return list.set(
        query()
          ? persons().map((p) => ({
              ...NONE,
              key: p.name,
              kind: 2,
              title: p.me ? `${p.display_name} (you)` : p.display_name,
              subtitle: p.in_chat ? `@${p.name}` : 'Has not opened the chat yet',
              who: p.display_name,
            }))
          : [],
      )
    }
    list.set(
      (messages.items() ?? []).map((hit) => ({
        ...NONE,
        key: hit.message.id,
        title: said(hit, marks()),
        subtitle: `${hit.message.mine ? 'You' : hit.message.person.display_name} · ${placeOf(hit.kind, hit.title, hit.message.person.display_name)}`,
        who: hit.message.person.display_name,
        at: hit.message.at,
      })),
    )
  })
  const open = ({ key }: Found) => {
    const m = messages.items()?.find((hit) => hit.message.id === key)?.message
    keep()
    if (m) showAt({ conversation: m.conversation, message: m.id, thread: m.thread })
  }
  const write = (p: Person) => {
    if (outside() || !p.in_chat) return
    keep()
    void openWith([p.name]).then((opened) => opened && iii.nav.popToRoot())
  }

  const chips = (): { of: ChipOf | null; filter: Filter | null }[] => [
    ...CHIPS.flatMap((of): { of: ChipOf; filter: Filter | null }[] => {
      const set = filters().filter((f) => isOf(of, f))
      return set.length > 0 ? set.map((filter) => ({ of, filter })) : [{ of, filter: null }]
    }),
    ...filters()
      .filter((f) => !CHIPS.some((of) => isOf(of, f)))
      .map((filter) => ({ of: null, filter })),
  ]
  const Chips = () => (
    <Scroll axis="horizontal" padding={[0, 12, 8, 12]}>
      <Row gap={8}>
        <For each={chips()}>
          {({ of, filter }) =>
            filter ? (
              <Chip
                testTag={`chip ${filter.text}`}
                text={chipLabel(filter)}
                selected
                icon="x"
                tone={filter.problem ? 'warning' : 'neutral'}
                a11yLabel={`Clear ${chipLabel(filter)}`}
                onPress={() => drop([filter])}
              />
            ) : (
              <Chip
                testTag={`chip ${of}`}
                text={of ? CHIP_NAMES[of] : ''}
                onPress={() => {
                  setChoosing(of)
                }}
              />
            )
          }
        </For>
      </Row>
    </Scroll>
  )

  const go = createMemo(() => goTo(conversations(), outside() ? [] : people(), bareWords()))
  const Header = () => (
    <Column gap={0}>
      <Show when={go().conversations.length + go().people.length > 0}>
        <Section>Go to</Section>
        <For each={go().conversations}>
          {(c) => (
            <ListRow
              testTag={`go ${c.id}`}
              title={c.title}
              subtitle={c.archived ? 'Archived' : c.member ? c.topic : 'Not joined'}
              chevron
              leading={<Avatar name={glyphOf(c).who} icon={glyphOf(c).icon} shape={glyphOf(c).shape} size={LEAD} />}
              onPress={() => {
                keep()
                openConversation(c.id)
              }}
            />
          )}
        </For>
        <For each={go().people}>
          {(p) => (
            <ListRow
              testTag={`go ${p.name}`}
              title={p.display_name}
              subtitle={`@${p.name}`}
              chevron
              leading={<Avatar name={p.display_name} size={LEAD} />}
              onPress={() => write(p)}
            />
          )}
        </For>
      </Show>
      <Show when={query()}>
        <Row padding={[8, 12]}>
          <Segmented
            testTag="tabs"
            weight={1}
            options={[many(TABS[0], messages.first()?.total), many(TABS[1], files.first()?.total), TABS[2]]}
            selected={tab()}
            onSelect={setTab}
          />
        </Row>
      </Show>
      <Show when={!query() && queries().length > 0}>
        <Section>Last searches</Section>
        <For each={queries()}>
          {(before) => (
            <ListRow
              testTag={`last ${before}`}
              title={before}
              icon="clock"
              onPress={() => {
                // With a space after it, so that its filters become chips.
                setWords(`${before} `)
                ask()
              }}
            />
          )}
        </For>
      </Show>
    </Column>
  )
  const begun = createMemo(() => begunNames(whole(), filters(), people(), conversations()).join(', '))
  const Nothing = () => (
    <EmptyState
      testTag="nothing"
      icon="search"
      title={begun() ? 'Go on with the name' : 'Nothing found'}
      description={begun() || (tab() === 2 ? `Nobody for “${bareWords()}”.` : nothing(whole(), filters()))}
      actions={
        <Show when={filters().length > 0}>
          <Button testTag="clear-filters" onPress={() => drop(filters())}>
            Clear the filters
          </Button>
        </Show>
      }
    />
  )
  return (
    <Page
      testTag="search-page"
      title="Search"
      top={
        <Column gap={0}>
          <Row padding={[8, 12]}>
            <TextField
              testTag="query"
              weight={1}
              autofocus
              clearable
              leadingIcon="search"
              keyboard="search"
              imeAction="search"
              placeholder="Messages, files, people"
              value={words()}
              onChange={type}
              onSubmit={() => {
                ask()
                keep()
              }}
            />
          </Row>
          <Chips />
        </Column>
      }
    >
      <List
        testTag="hits"
        weight={1}
        source={list}
        header={<Header />}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              titleLines={2}
              subtitle={row.subtitle}
              leading={<Avatar name={row.who} size={LEAD} />}
              trailing={<Timestamp at={row.at} style="short" role="small" tone="faint" />}
              onPress={open}
            />
          ),
          (row) => <SentRow row={row} find={(key) => files.items()?.find((it) => sentKey(it) === key)} />,
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              leading={<Avatar name={row.who} size={LEAD} />}
              onPress={(item: Found) => {
                const p = people().find((one) => one.name === item.key)
                if (p) write(p)
              }}
            />
          ),
        ]}
        footer={
          <Show when={tab() !== 2 && query()}>
            <More of={tab() === 1 ? files : messages}>
              <Text
                testTag="incomplete"
                role="small"
                tone="faint"
                visible={!!messages.first()?.incomplete}
                text="Search is on this machine. Messages from before it joined are not in it."
              />
            </More>
          </Show>
        }
        empty={
          <Show
            when={query()}
            fallback={
              <EmptyState
                testTag="idle"
                visible={queries().length === 0}
                icon="search"
                title="Search your messages"
                description="Private messages, too: this machine looks through its own copy."
              />
            }
          >
            <Show when={tab() !== 2} fallback={<Nothing />}>
              <NoRows of={tab() === 1 ? files : messages}>
                <Nothing />
              </NoRows>
            </Show>
          </Show>
        }
      />
      <Sheet
        testTag="choose"
        open={choosing() !== null}
        title={choosing() ? CHIP_NAMES[choosing() as ChipOf] : ''}
        onDismiss={() => setChoosing(null)}
      >
        <Show when={choosing()} keyed>
          {(of: ChipOf) => (of === 'date' ? <Days onChoose={choose} /> : <Rows of={of} onChoose={choose} />)}
        </Show>
      </Sheet>
    </Page>
  )
}

/** Rows in a Sheet: it brings its own sides. */
const IN = [8, 0] as const
const MOST = 40

/** Who, where, or what with. */
function Rows(props: { of: 'from' | 'in' | 'has'; onChoose: (filter: string) => void }) {
  const [text, setText] = createSignal('')
  const options = (): { key: string; title: string; who: string; icon: IconName | null; round: boolean }[] => {
    if (props.of === 'has')
      return HAS.map((h) => ({
        key: h.filter,
        title: h.label,
        who: '',
        icon: h.label === 'Link' ? 'link' : h.label === 'Pin' ? 'pin' : 'file',
        round: false,
      }))
    if (props.of === 'from')
      return peopleFor(people(), text()).map((p) => ({
        key: `from:@${p.name}`,
        title: p.me ? `${p.display_name} (you)` : p.display_name,
        who: p.display_name,
        icon: null,
        round: true,
      }))
    return placesFor(conversations(), me()?.name ?? '', text()).map(({ conversation: c, filter }) => ({
      key: filter,
      title: c.title,
      ...glyphOf(c),
      round: c.kind === 'direct',
    }))
  }
  return (
    <Column gap={8} padding={[0, 0, 16, 0]}>
      <Show when={props.of !== 'has'}>
        <TextField
          testTag="find-choice"
          clearable
          leadingIcon="search"
          keyboard="search"
          placeholder={props.of === 'from' ? 'Find a person' : 'Find a conversation'}
          value={text()}
          onChange={setText}
        />
      </Show>
      <Scroll height={props.of === 'has' ? null : 320}>
        <Column gap={0}>
          <For each={options().slice(0, MOST)}>
            {(o) => (
              <ListRow
                testTag={`choose ${o.key}`}
                padding={IN}
                title={o.title}
                leading={<Avatar name={o.who} icon={o.icon} shape={o.round ? 'circle' : 'rounded'} size={28} />}
                onPress={() => props.onChoose(o.key)}
              />
            )}
          </For>
          <Text
            visible={options().length === 0 || options().length > MOST}
            role="small"
            tone="muted"
            padding={IN}
            text={options().length === 0 ? `Nothing for “${text().trim()}”.` : 'Type a name to find the others.'}
          />
        </Column>
      </Scroll>
    </Column>
  )
}

const WAYS = [
  { label: 'On', filter: 'on' },
  { label: 'After', filter: 'after' },
  { label: 'Before', filter: 'before' },
]

function Days(props: { onChoose: (filter: string) => void }) {
  const [picking, setPicking] = createSignal(false)
  const [way, setWay] = createSignal(0)
  const [day, setDay] = createSignal<string | null>(null)
  return (
    <Column gap={12} padding={[4, 0, 16, 0]}>
      <Row wrap gap={8}>
        <For each={DAYS}>
          {(d) => <Chip testTag={`choose ${d.filter}`} text={d.label} onPress={() => props.onChoose(d.filter)} />}
        </For>
        <Chip testTag="pick-day" text="Pick a day…" selected={picking()} onPress={() => setPicking((now) => !now)} />
      </Row>
      <Show when={picking()}>
        <Segmented testTag="way" options={WAYS.map((w) => w.label)} selected={way()} onSelect={setWay} />
        <TimePicker testTag="day" kind="date" value={day()} onChange={setDay} />
        <Button
          testTag="choose-day"
          kind="primary"
          enabled={day() !== null}
          onPress={() => props.onChoose(`${WAYS[way()].filter}:${day()}`)}
        >
          Use this day
        </Button>
      </Show>
    </Column>
  )
}
