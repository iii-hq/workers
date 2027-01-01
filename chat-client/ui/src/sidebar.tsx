import {
  Button,
  Card,
  DropdownMenu,
  DropdownMenuItem,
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
  AtSign,
  BellRing,
  ChevronDown,
  ChevronRight,
  Ellipsis,
  Folder,
  KeyRound,
  Laptop,
  Lock,
  MessageSquare,
  Moon,
  PenLine,
  Plus,
  Search,
  ShieldAlert,
  SquarePen,
  Trash2,
  UserPlus,
  VolumeX,
  X,
} from '@iii-workers/icons'
import { type KeyboardEvent, type MouseEvent, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { type Conversation, lockedWords, type Person } from './api'
import { Avatar, Count, Tile, useWhen } from './bits'
import { KindGlyph } from './conversation'
import { ConversationMenu, SectionName, useConversationMenu } from './conversation-menu'
import { Glyph } from './custom'
import { hasDraft, useDrafts } from './drafts'
import { Head, HeadButton } from './head'
import { fold, setListOptions, useListOptions } from './list-options'
import {
  calls,
  countOf,
  isListed,
  isNew,
  type ListPart,
  listed,
  notWrittenTo,
  rowsOf,
  type Stays,
  staying,
} from './lists'
import { Menu } from './menu'
import { useChat } from './model'
import { askToNotify, canAskToNotify, dismissNotifyHint, useNotifyState } from './notices'
import { useTeamMenu } from './own'
import { PresentFace } from './presence'
import { useMenuPress } from './press'
import { withoutLast } from './query'
import { type Side, useScreen } from './screen'
import { type Find, keepSearch, Search as Searching } from './search'
import { lastWords, shortTitle } from './short'
import { isIn, VIEWS, type View } from './views'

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
  marks,
  under,
  at,
  said = [],
  menu,
  onOpen,
}: {
  selected: boolean
  glyph: ReactNode
  label: string
  strong?: boolean
  /** How much of it waits for the person. */
  badge?: number
  /** How many there are, which waits for nobody. */
  count?: number
  dim?: boolean
  draft?: boolean
  /** Right after the name: what somebody does. */
  after?: ReactNode
  /** At the end, before the count. */
  marks?: ReactNode
  /** A second line, which is there on a phone: what was said last, and when. */
  under?: string
  at?: string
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
    under,
    under && at,
  ].filter(Boolean)
  const row = {
    'aria-current': selected ? ('true' as const) : undefined,
    'aria-label': words.length > 1 || menu ? words.join(', ') : undefined,
    className: 'tc-row',
    'data-dim': dim ? '' : undefined,
    'data-strong': strong ? '' : undefined,
    'data-two': under === undefined ? undefined : '',
    title: label.length > 24 ? label : undefined,
  }
  const inside = (
    <>
      <span className="tc-row__glyph">{glyph}</span>
      <span className="tc-row__body">
        <span className="tc-row__line">
          <span className="tc-row__name">{label}</span>
          {after ? <span className="tc-row__after">{after}</span> : null}
          {at ? <time>{at}</time> : null}
        </span>
        {under === undefined ? null : <span className="tc-row__under">{under}</span>}
      </span>
      {draft || marks || badge || count ? (
        <span className="tc-row__marks">
          {draft ? <PenLine aria-hidden size={16} /> : null}
          {marks}
          {badge ? <Count of={badge} /> : null}
          {count ? <Count of={count} plain /> : null}
        </span>
      ) : null}
      {menu ? (
        <span className="tc-row__more" data-row-menu="">
          <DropdownMenu onOpenChange={setOpen} open={open}>
            <DropdownMenuTrigger aria-label={`${label}: more`} className="tc-tool">
              <Ellipsis size={16} />
            </DropdownMenuTrigger>
            {open ? menu : null}
          </DropdownMenu>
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
      data-open={open ? '' : undefined}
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
  /** What can be done with it. A finger that rests on the title opens it, too: on a phone no button is drawn. */
  menu?: (menu: { open: boolean; onOpenChange: (open: boolean) => void }) => ReactNode
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const press = useMenuPress(() => setOpen(true))
  return (
    <section aria-label={title} className="tc-section">
      <header className="tc-section__head" {...(menu ? press : undefined)}>
        <h3 className={uiClasses.eyebrow}>
          {fold ? (
            <button aria-expanded={!fold.folded} className="tc-section__fold" onClick={fold.toggle} type="button">
              <span>{title}</span>
              {fold.folded ? <ChevronRight size={16} /> : <ChevronDown size={16} />}
            </button>
          ) : (
            title
          )}
        </h3>
        {menu?.({ open, onOpenChange: setOpen })}
        {action ? (
          <IconButton className="tc-section__add" label={action.label} onClick={action.onClick} size="xs">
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

/** What there is across the conversations, above them. On a phone what is empty gives its room to the rest. */
function Views({ open }: { open: Side['is'] | null }) {
  const { model, narrow } = useScreen()
  const { still, within } = useStill(
    useChat(model, (s) =>
      VIEWS.filter((view) => view.when(s) || (!narrow && isIn(s)))
        .map((view) => view.id)
        .join(' '),
    ),
  )
  const shown = still.split(' ')
  const views = VIEWS.filter((view) => shown.includes(view.id))
  return views.length > 0 ? (
    <div className="tc-section" ref={within}>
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
      glyph={<Icon size={18} />}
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

/** What can be done with a section of one's own. */
function SectionMenu({
  section,
  onRename,
  onDelete,
  ...menu
}: {
  section: ListPart
  open: boolean
  onOpenChange: (open: boolean) => void
  onRename: () => void
  onDelete: () => void
}) {
  const { model, act } = useScreen()
  const sections = useChat(model, (s) => s.sections)
  const at = sections.findIndex((s) => s.id === section.id)
  const move = (place: number) => void act(() => model.call('section::set', { id: section.id, place }))
  return (
    <DropdownMenu {...menu}>
      <DropdownMenuTrigger asChild>
        <IconButton className="tc-section__menu" label={`${section.title}: more`} size="xs">
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <Menu align="end">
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
      </Menu>
    </DropdownMenu>
  )
}

/** What stands beside the name of somebody. `known`: the server says who is there. */
function besideName(person: Person | null | undefined, known: boolean) {
  const here = person?.active && known ? (person.active_now ? 'active' : 'away') : null
  return {
    after: person?.status?.emoji ? <Glyph emoji={person.status.emoji} /> : null,
    moon: person?.paused ? <Moon aria-hidden size={16} /> : null,
    said: [here, person?.status?.text, person?.paused && 'notifications paused'],
  }
}

/** Somebody they have not opened a conversation with. */
function PersonRow({ person: p, onOpen }: { person: Person; onOpen: () => void }) {
  const { status, narrow } = useScreen()
  const { after, moon, said } = besideName(p.in_chat ? p : null, status.can.people)
  return (
    <Row
      after={after}
      dim={!p.in_chat}
      glyph={p.in_chat ? <PresentFace person={p} size="sm" /> : <Avatar person={p} size="sm" />}
      label={p.display_name}
      marks={p.in_chat ? moon : narrow ? null : <span className="tc-row__meta">not here yet</span>}
      onOpen={onOpen}
      said={said}
      selected={false}
      under={narrow ? (p.in_chat ? (p.status?.text ?? `@${p.name}`) : 'Not here yet') : undefined}
    />
  )
}

/** The row of a conversation: what it is, who is there, and what waits in it. */
function TalkRow({
  conversation: c,
  selected,
  menu,
}: {
  conversation: Conversation
  selected: boolean
  menu?: ReactNode
}) {
  const { people, me, openConversation, status, narrow } = useScreen()
  const when = useWhen()
  const two = c.kind === 'direct' && c.people.length <= 2
  const other = two ? (c.people.find((p) => p.name !== me?.name) ?? null) : null
  const person = other && people.find((p) => p.name === other.name)
  const { moon, after, said } = besideName(person, status.can.people)
  const count = countOf(c)
  // That somebody means the person is more than that something was said.
  const named = c.kind === 'direct' ? 0 : calls(c)
  return (
    <Row
      after={after}
      at={narrow && c.last ? when.short(c.last.at) : undefined}
      badge={count || undefined}
      dim={c.muted || !c.member}
      draft={!selected && (c.draft || hasDraft(c.id))}
      glyph={two ? <PresentFace person={other ?? c.people[0]} size="sm" /> : <KindGlyph conversation={c} size={18} />}
      label={shortTitle(c, me?.name, people)}
      marks={
        <>
          {c.muted ? <VolumeX aria-hidden size={16} /> : null}
          {moon}
          {c.archived ? <span className="tc-row__meta">archived</span> : null}
          {named > 0 ? <AtSign aria-hidden className="tc-row__named" size={16} /> : null}
        </>
      }
      menu={menu}
      onOpen={() => openConversation(c.id)}
      said={[...said, c.muted && 'muted', named > 0 && 'you are named']}
      selected={selected}
      strong={isNew(c)}
      under={narrow ? (c.last ? lastWords(c.last, two, people) : (c.topic ?? '')) : undefined}
    />
  )
}

/** The ADE's own button of the column puts the list away: it remembers it, and has the focus from then on. */
function hideList(): void {
  const button = document.querySelector<HTMLButtonElement>('.tc-nav > button[aria-controls]')
  // Once the menu it was asked from is closed, which hands the focus back.
  window.setTimeout(() => {
    button?.focus({ preventScroll: true })
    button?.click()
  }, 50)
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
  const { model, status, people, conversations, openDirect, show, create, act, narrow, outside, letIn } = useScreen()
  const team = useTeamMenu({ onHide: narrow ? undefined : hideList })
  const loading = useChat(model, (s) => s.conversations === null)
  const sections = useChat(model, (s) => s.sections)
  const waiting = useChat(model, (s) => s.waiting)
  const machines = useChat(model, (s) => s.machines)
  useDrafts(conversations.map((c) => c.id))
  // Only a machine that is in can take another one out.
  const cameIn = outside ? [] : machines.filter((m) => m.new)
  const { query, set, typed, open: finding, change, close } = find
  /** Around the field, which is there while one searches. */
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
  const everybody = people.filter((p) => p.active)
  const others =
    !only && everybody.length <= SHOW_EVERYBODY && !options.folded.includes('directs')
      ? notWrittenTo(
          everybody.filter((p) => !p.me),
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
    if (at < 0) e.currentTarget.querySelector<HTMLElement>('[data-chat-search], [data-chat-find]')?.focus()
    else rows[Math.min(at, rows.length - 1)].focus()
  }

  const drawn = (part: ListPart) => {
    const folded = options.folded.includes(part.id)
    const head = {
      title: part.title,
      fold: { folded, toggle: () => fold(part.id) },
      menu: part.own
        ? (menu: { open: boolean; onOpenChange: (open: boolean) => void }) => (
            <SectionMenu
              {...menu}
              onDelete={() => void removeSection(part)}
              onRename={() => setRenaming(part)}
              section={part}
            />
          )
        : undefined,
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
          {/* On a phone the team's menu has it, and the new channel. */}
          {folded || narrow ? null : (
            <Row
              glyph={<Folder size={18} />}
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
      <Section {...head} key={part.id}>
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
        {!folded && everybody.length === 1 ? (
          <Row
            glyph={<UserPlus size={18} />}
            label="Invite your team"
            onOpen={() => show({ is: 'team' })}
            selected={false}
          />
        ) : null}
      </Section>
    )
  }

  const field = (
    <div className="tc-nav__search" ref={nav}>
      <SearchField
        aria-label="Search messages, channels and people"
        data-chat-search=""
        onChange={(typed) => change({ typed, open: true })}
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
    </div>
  )
  return (
    <PageSidebar
      className="tc-nav"
      collapsedActions={
        <>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <IconButton label="You, the team and the list" size="sm">
                <MessageSquare size={18} />
              </IconButton>
            </DropdownMenuTrigger>
            {team.beside}
          </DropdownMenu>
          <IconButton label="Search" onClick={onSearch} size="sm">
            <Search size={18} />
          </IconButton>
          {outside ? null : (
            <IconButton label="New message" onClick={() => create('direct')} size="sm">
              <SquarePen size={18} />
            </IconButton>
          )}
          {VIEWS.map(({ id, label, icon: Icon, side }) => (
            <IconButton key={id} label={label} onClick={() => show(side)} size="sm">
              <Icon size={18} />
            </IconButton>
          ))}
        </>
      }
      collapsible
      defaultWidth={288}
      expandRequest={searching}
      header={
        <Head
          glyph={
            <Tile own size="sm">
              <MessageSquare size={16} />
            </Tile>
          }
          instead={finding ? field : undefined}
          menu={{ label: 'You, the team and the list', content: team.items }}
          of="list"
          sub={team.sub}
          title="Team chat"
        >
          {finding ? (
            <HeadButton label="Close the search" onClick={leaveSearch}>
              <X size={18} />
            </HeadButton>
          ) : (
            <>
              <HeadButton data-chat-find="" label="Search" onClick={onSearch}>
                <Search size={18} />
              </HeadButton>
              {outside ? null : (
                <HeadButton label="New message" onClick={() => create('direct')}>
                  <SquarePen size={18} />
                </HeadButton>
              )}
            </>
          )}
        </Head>
      }
      label="Conversations"
      maxWidth={420}
      minWidth={240}
      narrow={narrow}
      onKeyDown={onKeyDown}
      resizable
      side={side}
      storageKey="chat-client:conversations"
    >
      {team.dialogs}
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
                <Row glyph={<Lock size={18} />} label={lockedWords(status)} onOpen={letIn} selected={false} />
              </Section>
            ) : null}
          </>
        )}
      </div>
      {outside ? null : <NotifyHint />}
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
