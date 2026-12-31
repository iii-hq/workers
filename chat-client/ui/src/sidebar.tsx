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
import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import { type Conversation, lockedWords } from './api'
import { Avatar } from './bits'
import { hasDraft, useDrafts } from './drafts'
import { useChat } from './model'
import { askToNotify, canAskToNotify, dismissNotifyHint, useNotifyState } from './notices'
import { listed } from './order'
import { type Side, useScreen } from './screen'
import { type Find, keepSearch, Search as Searching } from './search'
import { VIEWS, type View } from './views'

/** With more teammates than this, only the people already talked to are listed. */
const SHOW_EVERYBODY = 12

export function Row({
  selected,
  glyph,
  label,
  strong,
  badge,
  count,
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
  /** How many there are, which calls nobody. */
  count?: number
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
      {draft || trailing || badge || count ? (
        <span className={uiClasses.treeItemTrailing}>
          {draft ? <PenLine aria-hidden size={16} /> : null}
          {trailing}
          {badge ? <Badge variant="accent">{badge > 99 ? '99+' : badge}</Badge> : null}
          {count ? <Badge>{count > 99 ? '99+' : count}</Badge> : null}
        </span>
      ) : null}
    </button>
  )
}

export function Section({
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
function Views({ wide }: { wide: Side['is'] | null }) {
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
        <ViewRow key={view.id} selected={view.side.is === wide} view={view} />
      ))}
    </div>
  ) : null
}

function ViewRow({ view, selected }: { view: View; selected: boolean }) {
  const { label, icon: Icon, side, count, plain } = view
  const { model, show } = useScreen()
  const news = useChat(model, count)
  return (
    <Row
      badge={plain ? undefined : news}
      count={plain ? news : undefined}
      glyph={<Icon size={16} />}
      label={label}
      onOpen={() => show(side)}
      selected={selected}
      strong={!plain && news > 0}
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
  find,
  selected,
  wide,
  side,
  searching,
  onSearch,
  onNewChannel,
  onNewDirect,
}: {
  find: Find
  selected: string | null
  /** The view that has the conversation's place. */
  wide: Side['is'] | null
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
  const { query, open: finding, change, close } = find
  const nav = useRef<HTMLDivElement>(null)
  // Nothing is typed, and the person goes on elsewhere: the list is back.
  const idle = finding && query.trim() === ''
  useEffect(() => {
    if (!idle) return
    const leave = (e: Event) => {
      const to = e.target as Element
      if (!nav.current?.closest('.tc-nav')?.contains(to) && !to.closest?.('.tc-choose-pop')) close()
    }
    document.addEventListener('pointerdown', leave)
    document.addEventListener('focusin', leave)
    return () => {
      document.removeEventListener('pointerdown', leave)
      document.removeEventListener('focusin', leave)
    }
  }, [idle, close])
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
        draft={c.id !== selected && hasDraft(c.id)}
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
    // What a chip of the search opens is drawn elsewhere, and has arrows of its own.
    if (!e.currentTarget.contains(e.target as Element)) return
    const inSearch = (e.target as Element).closest('[data-chat-search], .tc-nav__search') !== null
    if (e.altKey || e.metaKey || e.ctrlKey || (e.key === 'Enter' && !inSearch)) return
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Enter') return
    if (e.nativeEvent.isComposing) return
    const rows = [...e.currentTarget.querySelectorAll<HTMLElement>('.tc-nav__list :is(.tc-row, .tc-hit, .tc-person)')]
    if (rows.length === 0 || (e.key === 'Enter' && !query.trim())) return
    e.preventDefault()
    if (e.key === 'Enter') {
      keepSearch(query)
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
        <div className="tc-nav__search" ref={nav}>
          <SearchField
            aria-label="Search messages, channels and people"
            data-chat-search=""
            onChange={(query) => change({ query, open: true })}
            onFocus={() => change({ open: true })}
            onKeyDown={(e) => {
              if (e.key !== 'Escape' || !finding) return
              e.stopPropagation()
              if (query) change({ query: '' })
              else {
                close()
                e.currentTarget.blur()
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
        {finding ? (
          <Searching find={find} />
        ) : loading ? (
          <div aria-hidden className="tc-nav__loading">
            {[70, 52, 61, 44].map((width) => (
              <Skeleton key={width} style={{ width: `${width}%` }} />
            ))}
          </div>
        ) : (
          <>
            <Views wide={wide} />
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
