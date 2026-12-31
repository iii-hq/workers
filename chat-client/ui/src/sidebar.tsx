import {
  Badge,
  Button,
  Card,
  IconButton,
  ListItem,
  PageSidebar,
  SearchField,
  Skeleton,
  uiClasses,
} from '@iii-dev/console-ui'
import { useDebounce } from '@iii-dev/console-ui/hooks'
import {
  BellRing,
  ChevronDown,
  ChevronRight,
  Hash,
  KeyRound,
  Laptop,
  Lock,
  PenLine,
  Plus,
  Search,
  ShieldAlert,
  UserPlus,
  Users,
  VolumeX,
  X,
} from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useState } from 'react'
import { type Conversation, type Hit, lockedWords, type Person } from './api'
import { Avatar, useWhen } from './bits'
import { hasDraft, useDrafts } from './drafts'
import { useChat } from './model'
import { askToNotify, canAskToNotify, dismissNotifyHint, useNotifyState } from './notices'
import { listed } from './order'
import { plain } from './plain'
import { say } from './say'
import { useScreen } from './screen'
import { VIEWS, type View } from './views'

/** With more teammates than this, only the people already talked to are listed. */
const SHOW_EVERYBODY = 12

function Row({
  selected,
  glyph,
  label,
  strong,
  badge,
  total,
  dim,
  draft,
  trailing,
  onOpen,
}: {
  selected: boolean
  glyph: ReactNode
  label: string
  strong?: boolean
  badge?: number
  /** A number that asks for nothing. */
  total?: number
  dim?: boolean
  draft?: boolean
  trailing?: ReactNode
  onOpen: () => void
}) {
  const said = [label, badge ? `${badge} unread` : strong ? 'unread' : '', draft ? 'draft' : ''].filter(Boolean)
  return (
    <button
      aria-current={selected ? 'true' : undefined}
      aria-label={said.length > 1 ? said.join(', ') : undefined}
      className={`${uiClasses.treeItem} tc-row`}
      data-dim={dim ? '' : undefined}
      data-strong={strong ? '' : undefined}
      onClick={onOpen}
      type="button"
    >
      <span className={uiClasses.treeItemIcon}>{glyph}</span>
      <span className={uiClasses.treeItemLabel}>{label}</span>
      {draft || trailing || badge || total ? (
        <span className={uiClasses.treeItemTrailing}>
          {draft ? <PenLine aria-hidden size={16} /> : null}
          {trailing}
          {badge ? <Badge variant="accent">{badge > 99 ? '99+' : badge}</Badge> : null}
          {total ? <Badge>{total}</Badge> : null}
        </span>
      ) : null}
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
  const { narrow } = useScreen()
  return (
    <section className={`${uiClasses.tree} tc-section`} data-narrow={narrow ? '' : undefined}>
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

/** What there is across the conversations, above them. */
function Views() {
  const { model, narrow } = useScreen()
  const shown = useChat(model, (s) =>
    VIEWS.filter((view) => view.when(s))
      .map((view) => view.id)
      .join(' '),
  ).split(' ')
  const views = VIEWS.filter((view) => shown.includes(view.id))
  return views.length > 0 ? (
    <div className={`${uiClasses.tree} tc-section`} data-narrow={narrow ? '' : undefined}>
      {views.map((view) => (
        <ViewRow key={view.id} view={view} />
      ))}
    </div>
  ) : null
}

const none = () => 0

function ViewRow({ view: { label, icon: Icon, side, count, total } }: { view: View }) {
  const { model, show } = useScreen()
  const news = useChat(model, count)
  const all = useChat(model, total ?? none)
  return (
    <Row
      badge={news || undefined}
      glyph={<Icon size={16} />}
      label={label}
      onOpen={() => show(side)}
      selected={false}
      strong={news > 0}
      total={all || undefined}
    />
  )
}

/** A question the list asks before its own rows: the whole of it opens where the answer is given. */
function Ask({ icon, children, onOpen }: { icon: ReactNode; children: ReactNode; onOpen: () => void }) {
  return (
    <ListItem
      className="tc-ask"
      label={children}
      leading={icon}
      onClick={onOpen}
      trailing={<ChevronRight aria-hidden size={16} />}
    />
  )
}

export function Sidebar({
  selected,
  side,
  searching,
  onSearch,
  onNewChannel,
  onNewDirect,
}: {
  selected: string | null
  side: 'left' | 'right'
  /** Another number asks for the search field, also of a list that was put away. */
  searching: number
  onSearch: () => void
  onNewChannel: () => void
  onNewDirect: () => void
}) {
  const { model, status, people, conversations, openConversation, openDirect, show, act, me, narrow, outside, letIn } =
    useScreen()
  const loading = useChat(model, (s) => s.conversations === null)
  const waiting = useChat(model, (s) => s.waiting)
  const machines = useChat(model, (s) => s.machines)
  useDrafts(conversations.map((c) => c.id))
  // Only a machine that is in can take another one out.
  const cameIn = outside ? [] : machines.filter((m) => m.new)
  const [query, setQuery] = useState('')
  const [browsing, setBrowsing] = useState(false)
  const { channels, others, archived, directs } = listed(conversations, selected)
  const talkedTo = new Set(directs.filter((c) => c.people.length === 2).flatMap((c) => c.people.map((p) => p.name)))
  const rest = people.filter((p) => !p.me && p.active && !talkedTo.has(p.name))
  const shown = people.filter((p) => p.active).length <= SHOW_EVERYBODY ? rest : []

  const row = (c: Conversation) => {
    const other =
      c.kind === 'direct' && c.people.length <= 2 ? (c.people.find((p) => p.name !== me?.name) ?? c.people[0]) : null
    return (
      <Row
        badge={c.muted && c.kind === 'direct' ? undefined : c.mentions || undefined}
        dim={c.muted}
        draft={c.id !== selected && (hasDraft(c.id) || c.draft)}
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
        trailing={c.muted ? <VolumeX aria-label="Muted" size={16} /> : null}
      />
    )
  }

  /** From the search to what it found, and up and down the list. */
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const inSearch = (e.target as Element).closest('[data-chat-search], .tc-nav__search') !== null
    if (e.altKey || e.metaKey || e.ctrlKey || (e.key === 'Enter' && !inSearch)) return
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Enter') return
    const rows = [...e.currentTarget.querySelectorAll<HTMLElement>('.tc-nav__list :is(.tc-row, .tc-hit)')]
    if (rows.length === 0 || (e.key === 'Enter' && !query.trim())) return
    e.preventDefault()
    if (e.key === 'Enter') {
      rows[0].click()
      return
    }
    const at = rows.indexOf(document.activeElement as HTMLElement) + (e.key === 'ArrowDown' ? 1 : -1)
    if (at < 0) e.currentTarget.querySelector<HTMLElement>('[data-chat-search]')?.focus()
    else rows[Math.min(at, rows.length - 1)].focus()
  }

  return (
    <PageSidebar
      className="tc-nav"
      collapsedActions={
        <>
          <IconButton label="Search" onClick={onSearch} size="sm">
            <Search size={16} />
          </IconButton>
          {VIEWS.map(({ id, label, icon: Icon, side }) => (
            <IconButton key={id} label={label} onClick={() => show(side)} size="sm">
              <Icon size={16} />
            </IconButton>
          ))}
        </>
      }
      collapsible
      defaultWidth={264}
      expandRequest={searching}
      header={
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
      }
      label="Conversations"
      maxWidth={400}
      minWidth={216}
      narrow={narrow}
      onKeyDown={onKeyDown}
      resizable
      side={side}
      storageKey="chat-client:conversations"
    >
      {waiting.length > 0 ? (
        <Ask icon={<Laptop size={16} />} onOpen={() => show({ is: 'machines' })}>
          <strong>{waiting.length === 1 ? waiting[0].name : `${waiting.length} machines`}</strong>{' '}
          {waiting.length === 1 ? 'asks' : 'ask'} to open your chat
        </Ask>
      ) : null}
      {cameIn.length > 0 ? (
        <Ask icon={<ShieldAlert size={16} />} onOpen={() => show({ is: 'machines' })}>
          <strong>{cameIn.length === 1 ? cameIn[0].name : `${cameIn.length} machines`}</strong> came into your chat. Is
          it yours?
        </Ask>
      ) : null}
      {status.code_not_kept ? (
        <Ask icon={<KeyRound size={16} />} onOpen={() => show({ is: 'machines' })}>
          Your recovery code is not saved yet
        </Ask>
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
            <Views />
            <Section action={outside ? undefined : { label: 'New channel', onClick: onNewChannel }} title="Channels">
              {channels.map(row)}
              {others.length + archived.length > 0 ? (
                <>
                  <button
                    aria-expanded={browsing}
                    className={`${uiClasses.treeItem} tc-row`}
                    onClick={() => setBrowsing(!browsing)}
                    type="button"
                  >
                    <span className={uiClasses.treeItemIcon}>
                      {browsing ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                    </span>
                    <span className={uiClasses.treeItemLabel}>
                      {[
                        others.length > 0 ? `${others.length} more` : '',
                        archived.length > 0 ? `${archived.length} archived` : '',
                      ]
                        .filter(Boolean)
                        .join(', ')}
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
                          trailing={
                            <span className={uiClasses.treeItemMeta}>{c.archived ? 'archived' : 'not joined'}</span>
                          }
                        />
                      ))
                    : null}
                </>
              ) : null}
            </Section>
            {!outside ? (
              <Section action={{ label: 'New message', onClick: onNewDirect }} title="Direct messages">
                {directs.map(row)}
                {shown.map((p) => (
                  <Row
                    dim={!p.in_chat}
                    glyph={<Avatar person={p} size="sm" />}
                    key={p.name}
                    label={p.display_name}
                    onOpen={() =>
                      p.in_chat ? void act(() => openDirect(p.name)) : show({ is: 'person', name: p.name })
                    }
                    selected={false}
                    trailing={p.in_chat ? null : <span className={uiClasses.treeItemMeta}>not here yet</span>}
                  />
                ))}
                {directs.length + shown.length === 0 ? (
                  <Row
                    glyph={<UserPlus size={16} />}
                    label="Invite your team"
                    onOpen={() => show({ is: 'team' })}
                    selected={false}
                  />
                ) : null}
              </Section>
            ) : status.locked ? (
              <Section title="Not open here yet">
                <Row glyph={<Lock size={16} />} label={lockedWords(status)} onOpen={letIn} selected={false} />
              </Section>
            ) : null}
          </>
        )}
      </div>
      {outside ? null : <NotifyHint />}
      <footer className="tc-nav__foot">
        <ListItem
          description={status.machine}
          label={me?.display_name ?? status.me?.display_name}
          leading={me ? <Avatar person={me} /> : null}
          onClick={() => (outside ? letIn() : show({ is: 'machines' }))}
          title={outside ? 'Let this machine in' : 'Your machines and recovery code'}
        />
      </footer>
    </PageSidebar>
  )
}

/** Without notices a chat is only read when somebody thinks of it, so it asks once, where the person is looking. */
function NotifyHint() {
  const state = useNotifyState()
  if (!canAskToNotify(state)) return null
  return (
    <Card className="tc-hint">
      <BellRing size={16} />
      <span>Get told of messages while you are elsewhere?</span>
      <IconButton label="Not now" onClick={dismissNotifyHint} size="xs">
        <X size={16} />
      </IconButton>
      <Button onClick={() => void askToNotify()} size="sm" variant="secondary">
        Turn on
      </Button>
    </Card>
  )
}

function Results({ query, onDone }: { query: string; onDone: () => void }) {
  const { model, conversations, people, openConversation, openThread, openDirect, act, outside } = useScreen()
  const when = useWhen()
  const wanted = useDebounce(query, 180)
  const [found, setFound] = useState<{ query: string; hits: Hit[]; error: string | null } | null>(null)
  useEffect(() => {
    let stale = false
    model.call<{ hits: Hit[] }>('message::search', { query: wanted, limit: 40 }).then(
      ({ hits }) => !stale && setFound({ query: wanted, hits, error: null }),
      (e) => !stale && setFound({ query: wanted, hits: [], error: say(e) }),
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
      .filter((p) => !outside && p.active && p.in_chat && !p.me && !direct.has(p.name))
      .filter((p) => fits(p.name) || fits(p.display_name))
      .slice(0, 6)
    return { talks, others }
  }, [conversations, people, query, outside])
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
                c.kind === 'direct' ? (
                  <Avatar person={c.people.find((p) => p.display_name === c.title) ?? c.people[0]} size="sm" />
                ) : c.kind === 'private' ? (
                  <Lock size={16} />
                ) : (
                  <Hash size={16} />
                )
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
            <button
              className={`${uiClasses.listItem} tc-hit`}
              key={hit.message.id}
              onClick={() => void open(hit)}
              type="button"
            >
              <Avatar person={hit.message.person} />
              <span className="tc-hit__body">
                <span className="tc-hit__head">
                  <strong>{hit.message.person.display_name}</strong>
                  <span>{hit.kind === 'direct' ? 'direct message' : `#${hit.title}`}</span>
                  <time>{when.short(hit.message.at)}</time>
                </span>
                <span className="tc-hit__text">{snippet(wordsOf(hit.message, query), query)}</span>
              </span>
            </button>
          ))}
        </Section>
      ) : null}
      {found?.error ? <p className="tc-nav__none">{found.error}</p> : null}
      {none && !found.error ? (
        <p className="tc-nav__none">Nothing found for “{query}”. Try fewer or other words.</p>
      ) : null}
    </>
  )
}

/** The words of a message, with the names of its files when one of them is what was found. */
function wordsOf({ text, files }: Hit['message'], query: string): string {
  const words = bare(query).split(/\s+/).filter(Boolean)
  const names = files.map((f) => f.name).filter((name) => !text || words.some((w) => bare(name).includes(w)))
  return [...names, text].filter(Boolean).join(' · ')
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
