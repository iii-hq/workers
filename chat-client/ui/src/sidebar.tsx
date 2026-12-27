import { Button, IconButton, SearchField, Skeleton } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import { BellRing, ChevronDown, ChevronRight, Hash, Laptop, Lock, PenLine, Plus, UserPlus, Users, VolumeX, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useState } from 'react'
import type { Conversation, Hit, Person } from './api'
import { Avatar, useWhen } from './bits'
import { hasDraft } from './composer'
import { useChat } from './model'
import { askToNotify, canAskToNotify, dismissNotifyHint, useNotifyState } from './notices'
import { plain } from './parse'
import { useScreen } from './screen'

/** With more teammates than this, only the people already talked to are listed. */
const SHOW_EVERYBODY = 12

function Row({
  selected,
  glyph,
  label,
  strong,
  badge,
  dim,
  trailing,
  onOpen,
}: {
  selected: boolean
  glyph: ReactNode
  label: string
  strong?: boolean
  badge?: number
  dim?: boolean
  trailing?: ReactNode
  onOpen: () => void
}) {
  return (
    <button
      aria-current={selected ? 'true' : undefined}
      aria-label={badge ? `${label}, ${badge} unread` : undefined}
      className="tc-row"
      data-dim={dim ? '' : undefined}
      data-strong={strong ? '' : undefined}
      onClick={onOpen}
      type="button"
    >
      <span className="tc-row__glyph">{glyph}</span>
      <span className="tc-row__label">{label}</span>
      {trailing}
      {badge ? <span className="tc-badge">{badge > 99 ? '99+' : badge}</span> : null}
    </button>
  )
}

function Section({
  title,
  action,
  children,
}: {
  title: string
  action?: { label: string; onClick: () => void }
  children: ReactNode
}) {
  return (
    <section className="tc-section">
      <header className="tc-section__head">
        <h3>{title}</h3>
        {action ? (
          <IconButton label={action.label} onClick={action.onClick} size="xs">
            <Plus size={16} />
          </IconButton>
        ) : null}
      </header>
      {children}
    </section>
  )
}

export function Sidebar({
  selected,
  onNewChannel,
  onNewDirect,
}: {
  selected: string | null
  onNewChannel: () => void
  onNewDirect: () => void
}) {
  const { model, status, people, conversations, openConversation, openDirect, show, act, me } = useScreen()
  const loading = useChat(model, (s) => s.conversations === null)
  const waiting = useChat(model, (s) => s.waiting)
  const [query, setQuery] = useState('')
  const [browsing, setBrowsing] = useState(false)
  const channels = conversations.filter((c) => c.kind !== 'direct' && c.member && !c.archived)
  const others = conversations.filter((c) => c.kind !== 'direct' && !c.member && !c.archived)
  const archived = conversations.filter((c) => c.kind !== 'direct' && c.archived)
  const directs = conversations
    .filter((c) => c.kind === 'direct' && (c.last || c.id === selected || c.unread > 0))
    .sort((a, b) => b.at - a.at)
  const talkedTo = new Set(
    directs.filter((c) => c.people.length === 2).flatMap((c) => c.people.map((p) => p.name)),
  )
  const rest = people.filter((p) => !p.me && p.active && !talkedTo.has(p.name))
  const listed = people.filter((p) => p.active).length <= SHOW_EVERYBODY ? rest : []

  const row = (c: Conversation) => {
    const other = c.kind === 'direct' && c.people.length <= 2 ? c.people.find((p) => p.name !== me?.name) ?? c.people[0] : null
    return (
      <Row
        badge={c.muted ? undefined : c.mentions || undefined}
        dim={c.muted}
        glyph={
          other ? (
            <Avatar person={other} size="sm" />
          ) : c.kind === 'direct' ? (
            <Users size={16} />
          ) : c.kind === 'private' ? (
            <Lock size={16} />
          ) : (
            <Hash size={16} />
          )
        }
        key={c.id}
        label={c.title}
        onOpen={() => openConversation(c.id)}
        selected={c.id === selected}
        strong={c.unread > 0 && !c.muted}
        trailing={
          c.muted ? (
            <VolumeX aria-label="Muted" className="tc-row__mark" size={16} />
          ) : c.id !== selected && hasDraft(c.id) ? (
            <PenLine aria-label="Draft" className="tc-row__mark" size={16} />
          ) : null
        }
      />
    )
  }

  return (
    <div className="tc-nav">
      <div className="tc-nav__search">
        <SearchField
          aria-label="Search messages, channels and people"
          data-chat-search=""
          onChange={setQuery}
          onKeyDown={(e) => {
            if (e.key === 'Escape' && query) {
              e.stopPropagation()
              setQuery('')
            }
          }}
          placeholder="Search"
          value={query}
        />
      </div>
      {waiting.length > 0 ? (
        <button className="tc-ask" onClick={() => show({ is: 'machines' })} type="button">
          <Laptop size={16} />
          <span>
            <strong>{waiting.length === 1 ? waiting[0].name : `${waiting.length} machines`}</strong>{' '}
            {waiting.length === 1 ? 'asks' : 'ask'} to open your chat
          </span>
          <ChevronRight size={16} />
        </button>
      ) : null}
      <div className="tc-nav__list">
        {query.trim() ? (
          <Results onDone={() => setQuery('')} query={query.trim()} />
        ) : loading ? (
          <div aria-hidden className="tc-nav__loading">
            {[70, 52, 61, 44].map((width) => (
              <Skeleton key={width} style={{ width: `${width}%` }} />
            ))}
          </div>
        ) : (
          <>
            <Section action={{ label: 'New channel', onClick: onNewChannel }} title="Channels">
              {channels.map(row)}
              {others.length + archived.length > 0 ? (
                <>
                  <button
                    aria-expanded={browsing}
                    className="tc-row tc-row--fold"
                    onClick={() => setBrowsing(!browsing)}
                    type="button"
                  >
                    <span className="tc-row__glyph">{browsing ? <ChevronDown size={16} /> : <ChevronRight size={16} />}</span>
                    <span className="tc-row__label">
                      {others.length > 0
                        ? `${others.length} more ${others.length === 1 ? 'channel' : 'channels'}`
                        : 'Archived'}
                    </span>
                  </button>
                  {browsing
                    ? [...others, ...archived].map((c) => (
                        <Row
                          dim
                          glyph={c.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />}
                          key={c.id}
                          label={c.title}
                          onOpen={() => openConversation(c.id)}
                          selected={c.id === selected}
                          trailing={<span className="tc-row__note">{c.archived ? 'archived' : 'not joined'}</span>}
                        />
                      ))
                    : null}
                </>
              ) : null}
            </Section>
            <Section action={{ label: 'New message', onClick: onNewDirect }} title="Direct messages">
              {directs.map(row)}
              {listed.map((p) => (
                <Row
                  dim={!p.in_chat}
                  glyph={<Avatar person={p} size="sm" />}
                  key={p.name}
                  label={p.display_name}
                  onOpen={() => (p.in_chat ? void act(() => openDirect(p.name)) : show({ is: 'person', name: p.name }))}
                  selected={false}
                  trailing={p.in_chat ? null : <span className="tc-row__note">not here yet</span>}
                />
              ))}
              {directs.length + listed.length === 0 ? (
                <button className="tc-row tc-row--fold" onClick={() => show({ is: 'team' })} type="button">
                  <span className="tc-row__glyph">
                    <UserPlus size={16} />
                  </span>
                  <span className="tc-row__label">Invite your team</span>
                </button>
              ) : null}
            </Section>
          </>
        )}
      </div>
      <NotifyHint />
      <footer className="tc-nav__foot">
        <button className="tc-row" onClick={() => show({ is: 'machines' })} title="Your machines and recovery code" type="button">
          <span className="tc-row__glyph">{me ? <Avatar person={me} size="sm" /> : null}</span>
          <span className="tc-row__label">{me?.display_name ?? status.me?.display_name}</span>
          <span className="tc-row__note">{status.machine}</span>
        </button>
      </footer>
    </div>
  )
}

/** Without notices a chat is only read when somebody thinks of it, so it asks once, where the person is looking. */
function NotifyHint() {
  const state = useNotifyState()
  if (!canAskToNotify(state)) return null
  return (
    <div className="tc-hint">
      <BellRing size={16} />
      <span>Get told of messages while you are elsewhere?</span>
      <Button onClick={() => void askToNotify()} size="sm" variant="secondary">
        Turn on
      </Button>
      <IconButton label="Not now" onClick={dismissNotifyHint} size="xs">
        <X size={16} />
      </IconButton>
    </div>
  )
}

function Results({ query, onDone }: { query: string; onDone: () => void }) {
  const { model, conversations, people, openConversation, openThread, openDirect, act } = useScreen()
  const when = useWhen()
  const wanted = useDebounce(query, 180)
  const [found, setFound] = useState<{ query: string; hits: Hit[]; error: string | null } | null>(null)
  useEffect(() => {
    let stale = false
    model.call<{ hits: Hit[] }>('message::search', { query: wanted, limit: 40 }).then(
      ({ hits }) => !stale && setFound({ query: wanted, hits, error: null }),
      (e) => !stale && setFound({ query: wanted, hits: [], error: errorMessage(e) }),
    )
    return () => {
      stale = true
    }
  }, [model, wanted])
  const starts = useMemo(() => {
    const text = query.toLowerCase().replace(/^[#@]/, '')
    const fits = (words: string) => words.toLowerCase().includes(text)
    const talks = conversations.filter((c) => fits(c.title)).slice(0, 6)
    const direct = new Set(talks.filter((c) => c.kind === 'direct').flatMap((c) => c.people.map((p) => p.name)))
    const others = people
      .filter((p) => p.active && p.in_chat && !p.me && !direct.has(p.name) && (fits(p.name) || fits(p.display_name)))
      .slice(0, 6)
    return { talks, others }
  }, [conversations, people, query])
  const open = async (hit: Hit) => {
    openConversation(hit.message.conversation, hit.message.thread ?? hit.message.id)
    if (hit.message.thread) openThread(hit.message.thread)
  }
  const person = (p: Person) => (
    <Row
      glyph={<Avatar person={p} size="sm" />}
      key={p.name}
      label={p.display_name}
      onOpen={() => {
        onDone()
        void act(() => openDirect(p.name))
      }}
      selected={false}
    />
  )
  const settled = found?.query === query
  const none = starts.talks.length + starts.others.length === 0 && settled && found.hits.length === 0
  return (
    <>
      {starts.talks.length + starts.others.length > 0 ? (
        <Section title="Go to">
          {starts.talks.map((c) => (
            <Row
              glyph={
                c.kind === 'direct' ? <Avatar person={c.people.find((p) => p.display_name === c.title) ?? c.people[0]} size="sm" /> : c.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />
              }
              key={c.id}
              label={c.title}
              onOpen={() => {
                onDone()
                openConversation(c.id)
              }}
              selected={false}
            />
          ))}
          {starts.others.map(person)}
        </Section>
      ) : null}
      {found && found.hits.length > 0 ? (
        <Section title="Messages">
          {found.hits.map((hit) => (
            <button className="tc-hit" key={hit.message.id} onClick={() => void open(hit)} type="button">
              <span className="tc-hit__head">
                <strong>{hit.message.person.display_name}</strong>
                <span>{hit.kind === 'direct' ? 'direct message' : `#${hit.title}`}</span>
                <time>{when.short(hit.message.at)}</time>
              </span>
              <span className="tc-hit__text">{snippet(hit.message.text || hit.message.files[0]?.name || '', query)}</span>
            </button>
          ))}
        </Section>
      ) : null}
      {found?.error ? <p className="tc-nav__none">{found.error}</p> : null}
      {none && !found.error ? <p className="tc-nav__none">Nothing found for “{query}”. Try fewer or other words.</p> : null}
    </>
  )
}

const bare = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** The part of a message around the first word that was looked for, with the words marked. */
function snippet(source: string, query: string): ReactNode {
  const text = plain(source)
  const words = bare(query).split(/\s+/).filter(Boolean)
  const flat = bare(text)
  // Only then does a place in one text mean the same place in the other.
  if (flat.length !== text.length) return text
  const marks = words
    .flatMap((w) => {
      const at = flat.indexOf(w)
      return at < 0 ? [] : [{ at, end: at + w.length }]
    })
    .sort((a, b) => a.at - b.at)
  if (marks.length === 0) return text
  let at = marks[0].at > 40 ? text.lastIndexOf(' ', marks[0].at - 24) + 1 : 0
  const parts: ReactNode[] = at > 0 ? ['…'] : []
  for (const m of marks) {
    // One word inside another is marked once.
    if (m.at < at) continue
    parts.push(text.slice(at, m.at), <mark key={m.at}>{text.slice(m.at, m.end)}</mark>)
    at = m.end
  }
  return [...parts, text.slice(at)]
}
