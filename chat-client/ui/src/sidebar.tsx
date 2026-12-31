import {
  Badge,
  Button,
  Card,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  ListItem,
  PageSidebar,
  SearchField,
  Skeleton,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import {
  ArrowDown,
  ArrowUp,
  BellRing,
  ChevronDown,
  ChevronRight,
  Ellipsis,
  KeyRound,
  Laptop,
  List,
  ListFilter,
  Lock,
  Moon,
  PenLine,
  Plus,
  Search,
  ShieldAlert,
  Trash2,
  UserPlus,
  VolumeX,
  X,
} from '@iii-workers/icons'
import { type KeyboardEvent, type MouseEvent, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { type Conversation, lockedWords, type Person } from './api'
import { Avatar } from './bits'
import { KindGlyph } from './conversation'
import { ConversationMenu, SectionName, useConversationMenu } from './conversation-menu'
import { Glyph } from './custom'
import { hasDraft, useDrafts } from './drafts'
import { fold, setListOptions, useListOptions } from './list-options'
import {
  calls,
  isListed,
  isNew,
  type ListOptions,
  type ListPart,
  listed,
  notWrittenTo,
  rowsOf,
  type Stays,
  staying,
} from './lists'
import { useChat } from './model'
import { askToNotify, canAskToNotify, dismissNotifyHint, useNotifyState } from './notices'
import { OwnRow } from './own'
import { useMenuPress } from './press'
import { withoutLast } from './query'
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
  after,
  trailing,
  said = [],
  menu,
  onOpen,
}: {
  selected: boolean
  glyph: ReactNode
  label: string
  strong?: boolean
  /** How often it calls the person. */
  badge?: number
  /** How many there are, which calls nobody. */
  count?: number
  dim?: boolean
  draft?: boolean
  /** Right after the name: what somebody does. */
  after?: ReactNode
  trailing?: ReactNode
  /** What the eye sees beside the name, in words. */
  said?: readonly (string | false | null | undefined)[]
  /** The content of its menu. */
  menu?: ReactNode
  onOpen: () => void
}) {
  const [open, setOpen] = useState(false)
  const press = useMenuPress(() => setOpen(true))
  const words = [
    label,
    ...said,
    badge ? `${badge} unread` : strong ? 'unread' : '',
    count ? `${count}` : '',
    draft ? 'draft' : '',
  ].filter(Boolean)
  const row = {
    'aria-current': selected ? ('true' as const) : undefined,
    'aria-label': words.length > 1 || menu ? words.join(', ') : undefined,
    className: `${uiClasses.treeItem} tc-row`,
    'data-dim': dim ? '' : undefined,
    'data-strong': strong ? '' : undefined,
    title: label.length > 24 ? label : undefined,
  }
  const inside = (
    <>
      <span className={uiClasses.treeItemIcon}>{glyph}</span>
      <span className={uiClasses.treeItemLabel}>{label}</span>
      {after ? <span className="tc-row__after">{after}</span> : null}
      {draft || trailing || badge || count || menu ? (
        <span className={uiClasses.treeItemTrailing}>
          {draft ? <PenLine aria-hidden size={16} /> : null}
          {trailing}
          {badge ? <Badge variant="accent">{badge > 99 ? '99+' : badge}</Badge> : null}
          {count ? <Badge>{count > 99 ? '99+' : count}</Badge> : null}
          {menu ? (
            <span className={uiClasses.treeItemActions} data-row-menu="">
              <DropdownMenu onOpenChange={setOpen} open={open}>
                <DropdownMenuTrigger aria-label={`${label}: more`} className={uiClasses.treeItemAction}>
                  <Ellipsis size={16} />
                </DropdownMenuTrigger>
                {open ? menu : null}
              </DropdownMenu>
            </span>
          ) : null}
        </span>
      ) : null}
    </>
  )
  if (!menu) {
    return (
      <button {...row} onClick={onOpen} type="button">
        {inside}
      </button>
    )
  }
  /** What is pressed in its menu, which stands in the row for the page, does not open the row. */
  const isRow = (e: MouseEvent | KeyboardEvent) =>
    e.currentTarget.contains(e.target as Node) && !(e.target as Element).closest('[data-row-menu]')
  return (
    // biome-ignore lint/a11y/useSemanticElements: a button cannot hold the button of its menu
    <div
      {...row}
      {...press}
      data-highlighted={open ? 'true' : undefined}
      onClick={(e) => isRow(e) && onOpen()}
      onKeyDown={(e) => {
        if (isRow(e) && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault()
          onOpen()
        } else press.onKeyDown(e)
      }}
      role="button"
      tabIndex={0}
    >
      {inside}
    </div>
  )
}

export function Section({
  title,
  action,
  fold,
  menu,
  children,
}: {
  title: string
  action?: { label: string; onClick: () => void }
  /** Its title folds it. */
  fold?: { folded: boolean; toggle: () => void }
  menu?: ReactNode
  children: ReactNode
}) {
  const { narrow } = useScreen()
  return (
    <section aria-label={title} className={`${uiClasses.tree} tc-section`} data-narrow={narrow ? '' : undefined}>
      <header className="tc-section__head">
        <h3>
          {fold ? (
            <button aria-expanded={!fold.folded} className="tc-section__fold" onClick={fold.toggle} type="button">
              <span>{title}</span>
              {fold.folded ? <ChevronRight size={16} /> : <ChevronDown size={16} />}
            </button>
          ) : (
            title
          )}
        </h3>
        {menu}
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

/**
 * No row comes or goes while the pointer or the keyboard is in the list: the others would move, and the second click
 * of a double click open another one. A draft is kept, and gets its row, as somebody goes from it to a conversation.
 */
function useStill(now: string): { still: string; within: (element: HTMLElement | null) => void } {
  const [still, setStill] = useState(now)
  const [list, setList] = useState<Element | null>(null)
  const within = useCallback((element: HTMLElement | null) => setList(element?.closest('.tc-nav') ?? null), [])
  useEffect(() => {
    const settle = () => {
      if (!list?.matches(':hover') && !list?.querySelector(':focus-visible')) setStill(now)
    }
    // They are out of it only after the event that says so.
    const later = () => requestAnimationFrame(settle)
    settle()
    list?.addEventListener('pointerleave', later)
    list?.addEventListener('focusout', later)
    return () => {
      list?.removeEventListener('pointerleave', later)
      list?.removeEventListener('focusout', later)
    }
  }, [now, list])
  return { still, within }
}

/** What there is across the conversations, above them. */
function Views({ open }: { open: Side['is'] | null }) {
  const { model, narrow } = useScreen()
  const { still, within } = useStill(
    useChat(model, (s) =>
      VIEWS.filter((view) => view.when(s))
        .map((view) => view.id)
        .join(' '),
    ),
  )
  const shown = still.split(' ')
  const views = VIEWS.filter((view) => shown.includes(view.id))
  return views.length > 0 ? (
    <div className={`${uiClasses.tree} tc-section`} data-narrow={narrow ? '' : undefined} ref={within}>
      {views.map((view) => (
        <ViewRow key={view.id} selected={view.side.is === open} view={view} />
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

/** Which conversations are listed and in which order, kept in this browser. */
function Options() {
  const { narrow } = useScreen()
  const { show, sort } = useListOptions()
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton aria-pressed={show === 'unread'} label="List options" size={narrow ? 'md' : 'sm'}>
          <ListFilter size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="tc-menu">
        <DropdownMenuRadioGroup
          onValueChange={(next) => setListOptions({ show: next as ListOptions['show'] })}
          value={show}
        >
          <DropdownMenuLabel>Show</DropdownMenuLabel>
          <DropdownMenuRadioItem closeOnClick value="all">
            All
          </DropdownMenuRadioItem>
          <DropdownMenuRadioItem closeOnClick value="unread">
            Unread only
          </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
        <DropdownMenuSeparator />
        <DropdownMenuRadioGroup
          onValueChange={(next) => setListOptions({ sort: next as ListOptions['sort'] })}
          value={sort}
        >
          <DropdownMenuLabel>Sort</DropdownMenuLabel>
          <DropdownMenuRadioItem closeOnClick value="recent">
            Recent
          </DropdownMenuRadioItem>
          <DropdownMenuRadioItem closeOnClick value="name">
            By name
          </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** What can be done with a section of one's own. */
function SectionMenu({
  section,
  onRename,
  onDelete,
}: {
  section: ListPart
  onRename: () => void
  onDelete: () => void
}) {
  const { model, act } = useScreen()
  const sections = useChat(model, (s) => s.sections)
  const at = sections.findIndex((s) => s.id === section.id)
  const move = (place: number) => void act(() => model.call('section::set', { id: section.id, place }))
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton className="tc-section__menu" label={`${section.title}: more`} size="xs">
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="tc-menu">
        <DropdownMenuItem onSelect={onRename}>
          <PenLine size={16} /> Rename
        </DropdownMenuItem>
        {at > 0 ? (
          <DropdownMenuItem onSelect={() => move(at - 1)}>
            <ArrowUp size={16} /> Move up
          </DropdownMenuItem>
        ) : null}
        {at < sections.length - 1 ? (
          <DropdownMenuItem onSelect={() => move(at + 1)}>
            <ArrowDown size={16} /> Move down
          </DropdownMenuItem>
        ) : null}
        <DropdownMenuItem onSelect={onDelete}>
          <Trash2 size={16} /> Delete
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** The row of a conversation: what it is, who is there, and what waits in it. */
/** What stands beside the name of somebody. `known`: the server says who is there. */
function besideName(person: Person | null | undefined, known: boolean) {
  const here = person?.active && known ? (person.active_now ? 'active' : 'away') : null
  return {
    dot: here ? <span className="tc-presence" data-is={here} /> : null,
    after: person?.status?.emoji ? <Glyph emoji={person.status.emoji} /> : null,
    moon: person?.paused ? <Moon aria-hidden size={16} /> : null,
    said: [here, person?.status?.text, person?.paused && 'notifications paused'],
  }
}

/** Somebody they have not opened a conversation with. */
function PersonRow({ person: p, onOpen }: { person: Person; onOpen: () => void }) {
  const { dot, after, moon, said } = besideName(p.in_chat ? p : null, useScreen().status.can.people)
  return (
    <Row
      after={after}
      dim={!p.in_chat}
      glyph={
        <span className="tc-face" data-size="sm">
          <Avatar person={p} size="sm" />
          {dot}
        </span>
      }
      label={p.display_name}
      onOpen={onOpen}
      said={said}
      selected={false}
      trailing={p.in_chat ? moon : <span className={uiClasses.treeItemMeta}>not here yet</span>}
    />
  )
}

function TalkRow({
  conversation: c,
  selected,
  menu,
}: {
  conversation: Conversation
  selected: boolean
  menu?: ReactNode
}) {
  const { people, me, openConversation, status } = useScreen()
  const other = c.kind === 'direct' && c.people.length <= 2 ? (c.people.find((p) => p.name !== me?.name) ?? null) : null
  const alone = c.kind === 'direct' && c.people.length <= 1
  const person = other && people.find((p) => p.name === other.name)
  const { dot, moon, ...beside } = besideName(person, status.can.people)
  return (
    <Row
      after={beside.after}
      badge={calls(c) || undefined}
      dim={c.muted || !c.member}
      draft={!selected && (c.draft || hasDraft(c.id))}
      glyph={
        other || alone ? (
          <span className="tc-face" data-size="sm">
            <Avatar person={other ?? c.people[0]} size="sm" />
            {dot}
          </span>
        ) : (
          <KindGlyph conversation={c} />
        )
      }
      label={c.title}
      menu={menu}
      onOpen={() => openConversation(c.id)}
      said={[...beside.said, c.muted && 'muted']}
      selected={selected}
      strong={isNew(c)}
      trailing={
        <>
          {c.muted ? <VolumeX aria-hidden size={16} /> : null}
          {moon}
          {c.archived ? <span className={uiClasses.treeItemMeta}>archived</span> : null}
        </>
      }
    />
  )
}

export function Sidebar({
  find,
  selected,
  open,
  side,
  searching,
  onSearch,
}: {
  find: Find
  /** The conversation on screen. */
  selected: string | null
  /** What stands beside it, or in its place. */
  open: Side['is'] | null
  side: 'left' | 'right'
  /** Another number asks for the search field, also of a list that was put away. */
  searching: number
  onSearch: () => void
}) {
  const { model, status, people, conversations, openDirect, show, create, act, me, narrow, outside, letIn } =
    useScreen()
  const loading = useChat(model, (s) => s.conversations === null)
  const sections = useChat(model, (s) => s.sections)
  const waiting = useChat(model, (s) => s.waiting)
  const machines = useChat(model, (s) => s.machines)
  useDrafts(conversations.map((c) => c.id))
  // Only a machine that is in can take another one out.
  const cameIn = outside ? [] : machines.filter((m) => m.new)
  const { query, set, typed, open: finding, change, close } = find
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
  /** Back to the list, and to the field one writes in. */
  const leaveSearch = () => {
    close()
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur()
    if (!matchMedia('(pointer: fine)').matches) return
    nav.current?.closest('.tc-page')?.querySelector<HTMLElement>('.tc-talk textarea')?.focus()
  }
  const [renaming, setRenaming] = useState<ListPart | null>(null)
  const { on, dialogs } = useConversationMenu()
  const { confirm, dialog } = useConfirm()
  const removeSection = async ({ id, title }: ListPart) => {
    // As many as there are, not as many as the list shows now.
    const held = conversations.filter((c) => c.section === id && !c.starred && isListed(c)).length
    const yes =
      held === 0 ||
      (await confirm({
        title: `Delete the section “${title}”?`,
        description: `${held === 1 ? 'The conversation in it goes' : `The ${held} conversations in it go`} back to Channels and Direct messages.`,
        confirmLabel: 'Delete',
      }))
    if (yes) await act(() => model.call('section::remove', { id }))
  }
  const options = useListOptions()
  const [stays, setStays] = useState<Stays>({ at: null, ids: new Set() })
  const stay = staying(stays, selected, conversations)
  if (stay !== stays) setStays(stay)
  const parts = listed(conversations, sections, options, selected, stay.ids)
  const only = options.show === 'unread'
  const team = people.filter((p) => p.active)
  const others =
    !only && team.length <= SHOW_EVERYBODY && !options.folded.includes('directs')
      ? notWrittenTo(
          team.filter((p) => !p.me),
          conversations,
        )
      : []

  /** From the search to what it found, and up and down the list. */
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    // The menus, and what a chip of the search opens, are drawn elsewhere and have keys of their own.
    if (e.defaultPrevented || !e.currentTarget.contains(e.target as Node)) return
    if (e.key === 'Escape' && finding) {
      e.stopPropagation()
      leaveSearch()
      return
    }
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
    const now = (document.activeElement as Element | null)?.closest('.tc-row, .tc-hit, .tc-person') as HTMLElement
    const at = rows.indexOf(now) + (e.key === 'ArrowDown' ? 1 : -1)
    if (at < 0) e.currentTarget.querySelector<HTMLElement>('[data-chat-search]')?.focus()
    else rows[Math.min(at, rows.length - 1)].focus()
  }

  const drawn = (part: ListPart) => {
    const folded = options.folded.includes(part.id)
    const head = {
      title: part.title,
      fold: { folded, toggle: () => fold(part.id) },
      menu: part.own ? (
        <SectionMenu onDelete={() => void removeSection(part)} onRename={() => setRenaming(part)} section={part} />
      ) : undefined,
    }
    const row = (c: Conversation) => (
      <TalkRow
        conversation={c}
        key={c.id}
        menu={c.member && !outside ? <ConversationMenu on={on(c)} /> : undefined}
        selected={c.id === selected}
      />
    )
    const rows = rowsOf(part, options.folded, selected)
      .filter((c) => !others.some((o) => o.conversation?.id === c.id))
      .map(row)
    if (part.id === 'channels') {
      return (
        <Section
          {...head}
          action={outside ? undefined : { label: 'New channel', onClick: () => create('channel') }}
          key={part.id}
        >
          {rows}
          {folded ? null : (
            <Row
              glyph={<List size={16} />}
              label="Browse channels"
              onOpen={() => show({ is: 'browse' })}
              selected={open === 'browse'}
            />
          )}
        </Section>
      )
    }
    if (part.id !== 'directs') {
      return (
        <Section {...head} key={part.id}>
          {rows}
        </Section>
      )
    }
    if (outside) return null
    return (
      <Section {...head} action={{ label: 'New message', onClick: () => create('direct') }} key={part.id}>
        {rows}
        {others.map(({ person: p, conversation: c }) =>
          c ? (
            row(c)
          ) : (
            <PersonRow
              key={p.name}
              onOpen={() => (p.in_chat ? void act(() => openDirect(p.name)) : show({ is: 'person', name: p.name }))}
              person={p}
            />
          ),
        )}
        {!folded && team.length === 1 ? (
          <Row
            glyph={<UserPlus size={16} />}
            label="Invite your team"
            onOpen={() => show({ is: 'team' })}
            selected={false}
          />
        ) : null}
      </Section>
    )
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
        <div className="tc-nav__search tc-nav__top" ref={nav}>
          <SearchField
            aria-label="Search messages, channels and people"
            data-chat-search=""
            onChange={(typed) => change({ typed, open: true })}
            // The Tab key passes by it on the way to the list.
            onClick={() => change({ open: true })}
            onKeyDown={(e) => {
              if (e.key === 'Backspace' && !typed && set) {
                change({ set: withoutLast(set) })
                return
              }
              if (e.key !== 'Escape' || !finding) return
              e.stopPropagation()
              // First what is looked for, then the search.
              if (query) change({ set: '', typed: '' })
              else leaveSearch()
            }}
            placeholder="Search"
            value={typed}
          />
          {finding ? null : <Options />}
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
      {dialogs}
      {dialog}
      {renaming ? (
        <SectionName
          label="Save"
          name={renaming.title}
          onClose={() => setRenaming(null)}
          onSave={(name) => model.call('section::set', { id: renaming.id, name })}
          title="Rename section"
        />
      ) : null}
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
            {only ? (
              <p className="tc-only">
                <span>Unread only</span>
                <button className="tc-link" onClick={() => setListOptions({ show: 'all' })} type="button">
                  Show all
                </button>
              </p>
            ) : null}
            <Views open={open} />
            {parts.map(drawn)}
            {outside && status.locked ? (
              <Section title="Not open here yet">
                <Row glyph={<Lock size={16} />} label={lockedWords(status)} onOpen={letIn} selected={false} />
              </Section>
            ) : null}
          </>
        )}
      </div>
      {outside ? null : <NotifyHint />}
      <footer className="tc-nav__foot">
        {me && !outside ? (
          <OwnRow me={me} />
        ) : (
          <ListItem
            description={status.machine}
            label={me?.display_name ?? status.me?.display_name}
            leading={me ? <Avatar person={me} /> : null}
            onClick={() => (outside ? letIn() : show({ is: 'machines' }))}
            title={outside ? 'Let this machine in' : 'Your machines and recovery code'}
          />
        )}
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
