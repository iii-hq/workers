import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Toggle,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import {
  Bot,
  Check,
  CircleAlert,
  Clock,
  Copy,
  Ellipsis,
  EyeOff,
  MessageSquareText,
  PenLine,
  ShieldAlert,
  Trash2,
} from '@iii-workers/icons'
import { memo, type ReactNode, useEffect, useRef, useState } from 'react'
import type { Message, Reaction } from './api'
import { ActButton, Avatar, namesOf, useWhen } from './bits'
import { QUICK } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { Files } from './files'
import { Smile } from './icons'
import { Text } from './rich'
import { useScreen } from './screen'

export interface MessageActions {
  react(message: Message, emoji: string, on: boolean): void
  edit(message: Message): void
  /** What waits to be sent does not go; `again` puts its words back in the field. */
  takeBack(message: Message, again: boolean): void
  remove(message: Message): void
  unread?(message: Message): void
  /** Absent inside a thread. */
  reply?(message: Message): void
}

const DOUBTS = {
  removed_machine: 'Signed by a machine this person had already removed. It may not be from them.',
  changed_key: 'Signed with another security key than the one you know. It may not be from them.',
}

export const MessageRow = memo(function MessageRow({
  message: m,
  grouped,
  highlighted,
  canWrite,
  actions,
}: {
  message: Message
  /** Under the same name as the one before. */
  grouped: boolean
  highlighted: boolean
  canWrite: boolean
  actions: MessageActions
}) {
  const { model, me, act, openPerson, openThread } = useScreen()
  const when = useWhen()
  const [menu, setMenu] = useState(false)
  const [picking, setPicking] = useState(false)
  const [copied, setCopied] = useState(false)
  const press = useLongPress(() => setMenu(true))
  const doubt = m.doubt ? (
    <p className="tc-message__doubt">
      <ShieldAlert size={16} /> {DOUBTS[m.doubt]}
    </p>
  ) : null
  if (m.happened) {
    return (
      <div className="tc-event" data-message={m.id}>
        <span>
          <strong>{m.mine ? 'You' : m.person.display_name}</strong> {m.happened}
        </span>
        <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
          {when.time(m.at)}
        </time>
        {doubt}
      </div>
    )
  }
  const sent = m.seq > 0 && !m.deleted
  const waiting = m.sending === 'waiting'
  return (
    <article
      aria-label={`${m.person.display_name}, ${when.time(m.at)}`}
      className="tc-message"
      data-grouped={grouped ? '' : undefined}
      data-highlighted={highlighted ? '' : undefined}
      data-mentions={m.mentions_me && !m.mine && !m.deleted ? '' : undefined}
      data-message={m.id}
      data-open={menu || picking ? '' : undefined}
      data-waiting={m.seq === 0 && waiting ? '' : undefined}
      tabIndex={-1}
      {...(sent ? press : {})}
    >
      <div className="tc-message__left">
        {grouped ? (
          <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
            {when.time(m.at).replace(/\s*[ap]\.?m\.?$/i, '')}
          </time>
        ) : (
          // The name beside it does the same: one stop for the keyboard, not two.
          <button aria-hidden onClick={() => openPerson(m.person.name)} tabIndex={-1} type="button">
            <Avatar person={m.person} />
          </button>
        )}
      </div>
      <div className="tc-message__main">
        {grouped ? null : (
          <header className="tc-message__head">
            <button className="tc-message__name" onClick={() => openPerson(m.person.name)} type="button">
              {m.person.display_name}
            </button>
            {m.agent ? (
              <Badge title={`An agent wrote this for ${m.person.display_name}`}>
                <Bot size={16} /> agent
              </Badge>
            ) : null}
            <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
              {when.time(m.at)}
            </time>
          </header>
        )}
        {m.deleted ? (
          <p className="tc-message__gone">This message was deleted</p>
        ) : (
          <>
            {m.text ? <Text text={m.text} /> : null}
            <Files message={m} />
          </>
        )}
        {doubt}
        {m.sending === 'failed' ? (
          <div className="tc-message__failed" role="alert">
            <CircleAlert size={16} />
            <span>{m.error ?? 'This was not sent.'}</span>
            <ActButton onAct={() => act(() => model.retry(m))} size="sm" variant="secondary">
              Try again
            </ActButton>
            <ActButton onAct={() => act(() => model.discard(m))} size="sm" variant="secondary">
              {m.seq === 0 ? 'Discard' : 'Undo'}
            </ActButton>
          </div>
        ) : null}
        {m.edited && !m.deleted ? <span className="tc-message__note">(edited)</span> : null}
        {waiting ? (
          <Waiting key={m.id}>
            {m.seq === 0 ? (
              <>
                {m.files.length === 0 ? (
                  <button className="tc-link" onClick={() => actions.takeBack(m, true)} type="button">
                    Edit
                  </button>
                ) : null}
                <button className="tc-link" onClick={() => actions.takeBack(m, false)} type="button">
                  Don't send
                </button>
              </>
            ) : null}
          </Waiting>
        ) : null}
        {m.reactions.length > 0 && !m.deleted ? (
          <div className="tc-reactions">
            {m.reactions.map((r) => (
              <ReactionChip
                disabled={!canWrite}
                key={r.emoji}
                me={me?.name}
                onToggle={() => actions.react(m, r.emoji, !r.mine)}
                reaction={r}
              />
            ))}
          </div>
        ) : null}
        {m.replies && actions.reply ? (
          <button className="tc-replies" onClick={() => openThread(m.id)} type="button">
            <span className="tc-replies__people">
              {m.replies.people.slice(0, 3).map((p) => (
                <Avatar key={p.name} person={p} size="sm" />
              ))}
            </span>
            <strong>
              {m.replies.count} {m.replies.count === 1 ? 'reply' : 'replies'}
            </strong>
            {m.replies.unread > 0 ? <Badge variant="accent">{m.replies.unread} new</Badge> : null}
            <span className="tc-replies__when">Last {when.short(m.replies.last_at).replace('Yesterday', 'yesterday')}</span>
          </button>
        ) : null}
      </div>
      {sent ? (
        <div className="tc-message__tools">
          {canWrite ? (
            <EmojiPicker
              onOpenChange={setPicking}
              onPick={(emoji) => actions.react(m, emoji, !m.reactions.some((r) => r.emoji === emoji && r.mine))}
              open={picking}
              trigger={
                <button
                  aria-label="Add a reaction"
                  className="tc-tool tc-tool--react"
                  title="Add a reaction"
                  type="button"
                >
                  <Smile size={16} />
                </button>
              }
            />
          ) : null}
          {canWrite && actions.reply ? (
            <IconButton label="Reply in a thread" onClick={() => actions.reply?.(m)} size="sm">
              <MessageSquareText size={16} />
            </IconButton>
          ) : null}
          <DropdownMenu onOpenChange={setMenu} open={menu}>
            <DropdownMenuTrigger aria-label="More about this message" className="tc-tool tc-tool--more">
              <Ellipsis size={16} />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="tc-menu">
              {/* A finger cannot rest on a message to see when it was written. */}
              <p className="tc-menu__when">{when.full(m.at)}</p>
              {canWrite ? (
                <div className="tc-menu__quick">
                  {QUICK.map((emoji) => (
                    <DropdownMenuItem
                      aria-label={`React with ${emoji}`}
                      key={emoji}
                      onSelect={() => actions.react(m, emoji, !m.reactions.some((r) => r.emoji === emoji && r.mine))}
                    >
                      {emoji}
                    </DropdownMenuItem>
                  ))}
                </div>
              ) : null}
              {canWrite ? (
                <DropdownMenuItem onSelect={() => setTimeout(() => setPicking(true))}>
                  <Smile size={16} /> More reactions
                </DropdownMenuItem>
              ) : null}
              {canWrite && actions.reply ? (
                <DropdownMenuItem onSelect={() => actions.reply?.(m)}>
                  <MessageSquareText size={16} /> Reply in a thread
                </DropdownMenuItem>
              ) : null}
              {m.text ? (
                <DropdownMenuItem
                  closeOnClick={false}
                  onSelect={async () => {
                    if (!(await copyText(m.text))) return
                    setCopied(true)
                    setTimeout(() => {
                      setCopied(false)
                      setMenu(false)
                    }, 900)
                  }}
                >
                  {copied ? <Check size={16} /> : <Copy size={16} />} {copied ? 'Copied' : 'Copy text'}
                </DropdownMenuItem>
              ) : null}
              {actions.unread && !m.mine ? (
                <DropdownMenuItem onSelect={() => actions.unread?.(m)}>
                  <EyeOff size={16} /> Mark unread from here
                </DropdownMenuItem>
              ) : null}
              {m.mine && canWrite ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={() => actions.edit(m)}>
                    <PenLine size={16} /> Edit
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => actions.remove(m)}>
                    <Trash2 size={16} /> Delete
                  </DropdownMenuItem>
                </>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      ) : null}
    </article>
  )
})

/** A finger held on a message opens its menu, as the "…" beside it does. */
function useLongPress(open: () => void) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const from = useRef({ x: 0, y: 0 })
  const opened = useRef(false)
  const stop = () => clearTimeout(timer.current)
  useEffect(() => () => clearTimeout(timer.current), [])
  return {
    onPointerDown: (e: React.PointerEvent) => {
      stop()
      opened.current = false
      if (e.pointerType !== 'touch' || !(e.target as Element).closest('.tc-message__main')) return
      from.current = { x: e.clientX, y: e.clientY }
      timer.current = setTimeout(() => {
        opened.current = true
        open()
      }, 450)
    },
    onPointerMove: (e: React.PointerEvent) => {
      if (Math.hypot(e.clientX - from.current.x, e.clientY - from.current.y) > 8) stop()
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    // The finger that opened the menu is not a tap beside it, which would close it, nor one on a link under it.
    onTouchEnd: (e: React.TouchEvent) => {
      if (opened.current && e.cancelable) e.preventDefault()
    },
  }
}

/** Said only when it takes longer than sending does. */
function Waiting({ children }: { children?: ReactNode }) {
  const [late, setLate] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), 1_200)
    return () => clearTimeout(timer)
  }, [])
  return late ? (
    <span className="tc-message__note">
      <Clock size={16} /> Waiting to be sent {children}
    </span>
  ) : null
}

function ReactionChip({
  reaction: r,
  me,
  disabled,
  onToggle,
}: {
  reaction: Reaction
  me: string | undefined
  disabled: boolean
  onToggle: () => void
}) {
  const people = [
    ...(r.mine ? [{ name: me ?? '', display_name: 'You' }] : []),
    ...r.people.filter((p) => p.name !== me),
  ]
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Toggle
            aria-label={`${r.emoji}, ${namesOf(people, 8)}`}
            className="tc-reaction"
            disabled={disabled}
            onPressedChange={onToggle}
            pressed={r.mine}
            size="sm"
            variant="outline"
          >
            <span>{r.emoji}</span> {r.people.length}
          </Toggle>
        }
      />
      <TooltipContent>{namesOf(people, 8)}</TooltipContent>
    </Tooltip>
  )
}
