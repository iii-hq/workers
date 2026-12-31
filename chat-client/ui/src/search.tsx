/** The search in the column of the list: a field, its filters as chips, where the words lead and what was found. */

import { Button, Input, Popover, PopoverContent, PopoverTrigger, SearchField } from '@iii-dev/console-ui'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { Clock, Hash, Lock, Users, X } from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import type { Conversation, Filter, Hits as Found, Hit as FoundOne, Person, Sent } from './api'
import { Avatar, useWhen } from './bits'
import { Said } from './custom'
import { Hit } from './hit'
import { Loading, NotRead, NotReadAgain, type Paged, ShowMore, usePages } from './pages'
import { PanelTabs } from './panels/panel'
import { PersonRow } from './panels/people'
import {
  bare,
  begunNames,
  CHIP_NAMES,
  CHIPS,
  type Chip,
  chipLabel,
  chipsOf,
  DAYS,
  goTo,
  HAS,
  isOf,
  joined,
  looked,
  nothing,
  peopleFor,
  placesFor,
  put,
  remembered,
  settled,
  snippet,
  standing,
  without,
} from './query'
import { useScreen } from './screen'
import { Row, Section } from './sidebar'
import { place, wordsOf } from './telling'
import { SentRow } from './thumb'
import { usePlace } from './when'

/* what is looked for */

type Tab = 'messages' | 'files' | 'people'

export interface Finding {
  /** The search stands in the place of the list, also before something is typed. */
  open: boolean
  /** The filters that are chips, and are not in the field any more. */
  set: string
  /** What is in the field. */
  typed: string
  tab: Tab
  /** The hit that was opened last. */
  at: string | null
}

const NOTHING: Finding = { open: false, set: '', typed: '', tab: 'messages', at: null }

/** `query` is all of it. */
export type Find = Finding & { query: string; change: (to: Partial<Finding>) => void; close: () => void }

/** Kept by the page: on a narrow screen the list is away while one looks at what was found. */
export function useFind(): Find {
  const [state, setState] = useState(NOTHING)
  const change = useCallback((to: Partial<Finding>) => setState((was) => ({ ...was, ...to })), [])
  const close = useCallback(() => setState(NOTHING), [])
  return useMemo(() => ({ ...state, query: joined(state.set, state.typed), change, close }), [state, change, close])
}

/* the last searches, of this browser */

const STORED = 'chat-client:searches'

function lastSearches(): string[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(STORED) ?? '[]')
    return Array.isArray(kept) ? kept.filter((q) => typeof q === 'string') : []
  } catch {
    return []
  }
}

function keepSearches(searches: readonly string[]): void {
  try {
    if (searches.length > 0) localStorage.setItem(STORED, JSON.stringify(searches))
    else localStorage.removeItem(STORED)
  } catch {
    // A browser that keeps nothing.
  }
}

/** Another team or person: nothing of the one before stays. */
export const forgetSearches = () => keepSearches([])

export const keepSearch = (query: string) => keepSearches(remembered(lastSearches(), query))

/* the chips */

interface Choice {
  id: string
  label: string
  glyph?: ReactNode
  hint?: string
}

/** A few things to choose one of, by the arrows or the first by Enter. */
function Choose({
  label,
  options,
  typed,
  onType,
  onChoose,
}: {
  label: string
  options: readonly Choice[]
  /** With a field to find one. */
  typed?: string
  onType?: (text: string) => void
  onChoose: (id: string) => void
}) {
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const stops = [...e.currentTarget.querySelectorAll<HTMLElement>('input, .tc-choice')]
    const at = stops.indexOf(e.target as HTMLElement)
    if (e.key === 'Enter' && (e.target as HTMLElement).matches('input') && options[0] && !e.nativeEvent.isComposing) {
      e.preventDefault()
      onChoose(options[0].id)
    }
    const to = e.key === 'ArrowDown' ? stops[at + 1] : e.key === 'ArrowUp' ? stops[at - 1] : null
    if (!to) return
    e.preventDefault()
    to.focus()
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the keys are for the field and the buttons in it
    <div className="tc-choose" onKeyDown={onKeyDown}>
      {onType ? (
        <SearchField aria-label={label} autoFocus onChange={onType} placeholder={label} value={typed ?? ''} />
      ) : null}
      <div className="tc-choose__list">
        {options.map((o) => (
          <button className="tc-choice" key={o.id} onClick={() => onChoose(o.id)} type="button">
            {o.glyph}
            <span className="tc-choice__label">{o.label}</span>
            {o.hint ? <span className="tc-choice__hint">{o.hint}</span> : null}
          </button>
        ))}
        {options.length === 0 ? <p className="tc-emoji__none">Nobody and nothing is called “{typed}”</p> : null}
      </div>
    </div>
  )
}

export function ConversationGlyph({ conversation: c }: { conversation: Conversation }) {
  const { me } = useScreen()
  if (c.kind === 'direct') {
    const others = c.people.filter((p) => p.name !== me?.name)
    return others.length > 1 ? <Users size={16} /> : <Avatar person={others[0] ?? c.people[0]} size="sm" />
  }
  return c.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />
}

/** What a chip can be about. Answers with the filter as it is typed. */
function Options({ chip, onChoose }: { chip: Chip; onChoose: (filter: string, more?: boolean) => void }) {
  const { people, conversations, me } = useScreen()
  const [typed, setTyped] = useState('')
  const [after, setAfter] = useState('')
  const [before, setBefore] = useState('')
  const [first, second] = [useId(), useId()]
  if (chip === 'from') {
    const known = peopleFor(people, typed).sort((a, b) => Number(b.active) - Number(a.active))
    return (
      <Choose
        label="Find a person"
        onChoose={onChoose}
        onType={setTyped}
        options={known.map((p) => ({
          id: `from:@${p.name}`,
          label: p.me ? `${p.display_name} (you)` : p.display_name,
          glyph: <Avatar person={p} size="sm" />,
          hint: `@${p.name}`,
        }))}
        typed={typed}
      />
    )
  }
  if (chip === 'in') {
    return (
      <Choose
        label="Find a conversation"
        onChoose={onChoose}
        onType={setTyped}
        options={placesFor(conversations, me?.name ?? '', typed).map(({ conversation: c, filter }) => ({
          id: filter,
          label: c.title,
          glyph: <ConversationGlyph conversation={c} />,
          hint: c.archived ? 'archived' : undefined,
        }))}
        typed={typed}
      />
    )
  }
  if (chip === 'has') {
    return (
      <Choose label="What it has" onChoose={onChoose} options={HAS.map((h) => ({ id: h.filter, label: h.label }))} />
    )
  }
  return (
    <>
      <Choose label="When" onChoose={onChoose} options={DAYS.map((d) => ({ id: d.filter, label: d.label }))} />
      <div className="tc-choose__days">
        <label htmlFor={first}>After</label>
        <Input
          id={first}
          onChange={(day: string) => {
            setAfter(day)
            if (day) onChoose(`after:${day}`, true)
          }}
          type="date"
          value={after}
        />
        <label htmlFor={second}>Before</label>
        <Input
          id={second}
          onChange={(day: string) => {
            setBefore(day)
            if (day) onChoose(`before:${day}`, true)
          }}
          type="date"
          value={before}
        />
      </div>
    </>
  )
}

interface Set {
  find: Find
  /** The filters that are set, as chips or in what is typed. */
  filters: readonly Filter[]
}

/** One filter that is set, or one that could be. */
function FilterChip({
  find,
  filters,
  chip,
  filter,
  onChosen,
}: Set & { chip: Chip; filter?: Filter; onChosen: () => void }) {
  const [open, setOpen] = useState(false)
  const { set, change } = find
  const choose = (text: string, more = false) => {
    // The days of a period: the other end of it stays, and so does what they are chosen in.
    const is = text.slice(0, text.indexOf(':'))
    const same = filters.find((f) => f.is === is) ?? filters.find((f) => f.is === 'on')
    change({ set: put(set, text, more ? same : filter).trim() })
    if (more) return
    setOpen(false)
    onChosen()
  }
  const name = CHIP_NAMES[chip]
  return (
    <Popover onOpenChange={setOpen} open={open}>
      {filter ? (
        <SetChip filter={filter} find={find} name={name}>
          <PopoverTrigger
            render={
              <button className="tc-filter__of" type="button">
                {chipLabel(filter)}
              </button>
            }
          />
        </SetChip>
      ) : (
        <PopoverTrigger
          render={
            <button className="tc-filter" type="button">
              {name}
            </button>
          }
        />
      )}
      <PopoverContent align="start" aria-label={name} className="tc-choose-pop">
        <Options chip={chip} onChoose={choose} />
      </PopoverContent>
    </Popover>
  )
}

function SetChip({ filter, find, name, children }: { filter: Filter; find: Find; name: string; children: ReactNode }) {
  return (
    <span
      className="tc-filter"
      data-set=""
      data-wrong={filter.problem ? '' : undefined}
      title={filter.problem ?? undefined}
    >
      {children}
      <button
        aria-label={`Clear ${name}`}
        className="tc-filter__off"
        onClick={() => find.change({ set: without(find.set, [filter]) })}
        type="button"
      >
        <X size={16} />
      </button>
    </span>
  )
}

function Filters({ find, filters }: Set) {
  const box = useRef<HTMLDivElement>(null)
  // The chip that was pressed is drawn anew: one goes on typing.
  const type = () => {
    const field = box.current?.closest('.tc-nav')?.querySelector<HTMLInputElement>('[data-chat-search]')
    setTimeout(() => field?.focus())
  }
  return (
    // biome-ignore lint/a11y/useSemanticElements: a fieldset is for a form
    <div aria-label="Filters" className="tc-filters" ref={box} role="group">
      {CHIPS.flatMap((chip) => {
        const set = filters.filter((f) => isOf(chip, f))
        return (set.length > 0 ? set : [undefined]).map((filter, i) => (
          <FilterChip chip={chip} filter={filter} filters={filters} find={find} key={`${chip} ${i}`} onChosen={type} />
        ))
      })}
      {filters.map((f) =>
        f.is === 'is' ? (
          <SetChip filter={f} find={find} key={f.start} name="Saved">
            <button className="tc-filter__of" disabled type="button">
              {chipLabel(f)}
            </button>
          </SetChip>
        ) : null,
      )}
    </div>
  )
}

/* what was found */

const hits = (answer: Found) => answer.hits
const files = (answer: Sent) => answer.files

export function Search({ find }: { find: Find }) {
  const { zone, hour12 } = usePlace()
  const wanted = useDebounce(find.query.trim(), 180)
  const typed = find.query.trim()
  const asked = useMemo(() => (typed && wanted ? { query: wanted, zone, hour12 } : null), [typed, wanted, zone, hour12])
  const messages = usePages('message::search', asked, hits, 30)
  const known = messages.first?.filters
  const { people, conversations } = useScreen()
  const { set, typed: words, query, change } = find
  const chips = useMemo(() => chipsOf(set, known ?? []), [set, known])
  const filters = useMemo(() => {
    const written = known ? standing(query, known).filter((f) => f.start >= joined(set, '').length) : []
    return [...chips, ...written]
  }, [chips, known, query, set])
  useEffect(() => {
    const next = settled(set, words, filters, people, conversations)
    if (next) change(next)
  }, [set, words, filters, people, conversations, change])
  return (
    <>
      <Filters filters={chips} find={find} />
      {asked ? (
        <Results asked={asked} filters={filters} find={find} messages={messages} />
      ) : typed ? null : (
        <LastSearches onChoose={(query) => change({ set: '', typed: `${query} ` })} />
      )}
    </>
  )
}

function LastSearches({ onChoose }: { onChoose: (query: string) => void }) {
  const [searches, setSearches] = useState(lastSearches)
  if (searches.length === 0) return null
  return (
    <Section title="Last searches">
      {searches.map((query) => (
        <Row glyph={<Clock size={16} />} key={query} label={query} onOpen={() => onChoose(query)} selected={false} />
      ))}
      <div className="tc-found-more">
        <Button
          onClick={() => {
            forgetSearches()
            setSearches([])
          }}
          size="sm"
          type="button"
          variant="quiet"
        >
          Clear
        </Button>
      </div>
    </Section>
  )
}

const TABS = [
  { id: 'messages', label: 'Messages' },
  { id: 'files', label: 'Files' },
  { id: 'people', label: 'People' },
] as const

function Results({
  find,
  filters,
  asked,
  messages,
}: Set & { asked: { query: string }; messages: Paged<FoundOne, Found> }) {
  const { conversations, people, openConversation, openDirect, act, outside } = useScreen()
  const { query, tab, change, close } = find
  const words = without(query, filters)
  const go = useMemo(() => goTo(conversations, outside ? [] : people, words), [conversations, people, words, outside])
  const some = go.conversations.length + go.people.length > 0
  return (
    <>
      {some ? (
        <Section title="Go to">
          {go.conversations.map((c) => (
            <Row
              dim={c.archived}
              glyph={<ConversationGlyph conversation={c} />}
              key={c.id}
              label={c.title}
              onOpen={() => {
                close()
                openConversation(c.id)
              }}
              selected={false}
            />
          ))}
          {go.people.map((p) => (
            <Row
              glyph={<Avatar person={p} size="sm" />}
              key={p.name}
              label={p.display_name}
              onOpen={() => {
                close()
                void act(() => openDirect(p.name))
              }}
              selected={false}
            />
          ))}
        </Section>
      ) : null}
      <div className="tc-found-tabs">
        <PanelTabs<Tab> onChange={(tab) => change({ tab })} tabs={TABS} value={tab} />
      </div>
      {tab === 'messages' ? (
        <Messages find={find} filters={filters} list={messages} waits={messages.asked?.query !== asked.query} />
      ) : tab === 'files' ? (
        <FoundFiles asked={asked} filters={filters} find={find} />
      ) : (
        <FoundPeople people={people} words={words} />
      )}
      {tab !== 'people' && messages.first?.incomplete ? (
        <div className="tc-found-more">
          <p>Search is on this machine. Messages from before it joined are not in it.</p>
        </div>
      ) : null}
    </>
  )
}

function Nothing({ find, filters }: Set) {
  const { people, conversations } = useScreen()
  const names = begunNames(find.query, filters, people, conversations)
  if (names.length > 0) {
    return (
      <div className="tc-found-none" role="status">
        <p>Go on with the name, like {names.join(', ')}.</p>
      </div>
    )
  }
  return (
    <div className="tc-found-none" role="status">
      <strong>Nothing found</strong>
      <p>{nothing(find.query, filters)}</p>
      {filters.length > 0 ? (
        <Button
          onClick={() => find.change({ set: '', typed: without(find.query, filters) })}
          size="sm"
          type="button"
          variant="secondary"
        >
          Clear the filters
        </Button>
      ) : null}
    </div>
  )
}

const unread = { title: 'The search did not work' }

function Messages({ find, filters, list, waits }: Set & { list: Paged<FoundOne, Found>; waits: boolean }) {
  const { people, openConversation, openThread } = useScreen()
  const when = useWhen()
  const again = () => void list.again()
  if (!list.items) return list.error ? <NotRead {...unread} error={list.error} onAgain={again} /> : <Loading />
  if (list.items.length === 0) return waits ? <Loading /> : <Nothing filters={filters} find={find} />
  const words = looked(without(find.query, filters))
  const open = ({ message: m }: FoundOne) => {
    keepSearch(find.query)
    find.change({ at: m.id })
    openConversation(m.conversation, m.thread ?? m.id)
    if (m.thread) openThread(m.thread)
  }
  return (
    <>
      {list.error ? <NotReadAgain error={list.error} onAgain={again} /> : null}
      {list.items.map((hit) => {
        const { message: m } = hit
        return (
          <Hit
            at={when.short(m.at)}
            glyph={<Avatar person={m.person} />}
            key={m.id}
            onOpen={() => open(hit)}
            selected={find.at === m.id}
            text={<Marked text={found(hit, words, people)} words={words} />}
            where={place(hit.kind, hit.title, m.person.display_name)}
            who={m.mine ? 'You' : m.person.display_name}
          />
        )
      })}
      <div className="tc-found-more">
        <ShowMore of={list} />
      </div>
    </>
  )
}

/** The words of a message, with the names of its files when one of them is what was found. */
function found({ message: m }: FoundOne, words: readonly string[], people: readonly Person[]): string {
  const names = m.files.map((f) => f.name).filter((name) => words.some((w) => bare(name).includes(w)))
  return m.text ? [...names, wordsOf({ text: m.text, files: [] }, people)].join(' · ') : wordsOf(m)
}

const Marked = ({ text, words }: { text: string; words: readonly string[] }) =>
  snippet(text, words).map((piece, i) =>
    piece.marked ? <mark key={i}>{piece.text}</mark> : <Said key={i} text={piece.text} />,
  )

function FoundFiles({ find, filters, asked }: Set & { asked: { query: string } }) {
  const list = usePages('file::list', { ...asked }, files, 30)
  const again = () => void list.again()
  if (!list.items) return list.error ? <NotRead {...unread} error={list.error} onAgain={again} /> : <Loading />
  if (list.items.length === 0)
    return list.asked?.query === asked.query ? <Nothing filters={filters} find={find} /> : <Loading />
  return (
    <>
      <ul className="tc-people tc-found-files">
        {list.items.map((it) => (
          <SentRow item={it} key={`${it.message} ${it.file?.id ?? it.url}`} />
        ))}
      </ul>
      <div className="tc-found-more">
        <ShowMore of={list} />
      </div>
    </>
  )
}

function FoundPeople({ people, words }: { people: readonly Person[]; words: string }) {
  const { openPerson } = useScreen()
  const known = words ? peopleFor(people, words) : people
  if (known.length === 0)
    return (
      <div className="tc-found-none" role="status">
        <strong>Nothing found</strong>
        <p>Nobody on the team is called “{words}”.</p>
      </div>
    )
  return (
    <ul className="tc-people tc-found-files">
      {known.map((p) => (
        <li key={p.name}>
          <PersonRow onOpen={() => openPerson(p.name)} person={p} />
        </li>
      ))}
    </ul>
  )
}
