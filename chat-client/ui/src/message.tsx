import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
  IconButton,
  Toggle,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@iii-dev/console-ui'
import { Bookmark, Bot, Check, CircleAlert, Clock, Ellipsis, Pin, ShieldAlert } from '@iii-workers/icons'
import { Fragment, memo, type ReactNode, useEffect, useRef, useState } from 'react'
import type { Message, Reaction } from './api'
import { ActButton, Avatar, firstName, namesOf, Tile, useWhen } from './bits'
import { QUICK } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { Files } from './files'
import { ForwardCard } from './forward'
import { Smile } from './icons'
import { barOf, labelOf, type MessageAction, type MessageActions, menuOf, type OnMessage } from './message-actions'
import { sameDay } from './order'
import { plain } from './plain'
import { Previews } from './previews'
import { Line, Text } from './rich'
import { useScreen } from './screen'
import { PickTime, WhenItems } from './when'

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
  const screen = useScreen()
  const { model, me, people, conversations, act, openPerson, openThread } = screen
  const when = useWhen()
  const [menu, setMenu] = useState(false)
  const [picking, setPicking] = useState(false)
  const [reminding, setReminding] = useState(false)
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
  // Of one that was deleted, what stands under it can still be linked.
  const sent = m.seq > 0 && (!m.deleted || m.replies !== null)
  const waiting = m.sending === 'waiting'
  // Once the menu is away: it would take the focus back.
  const pick = () => setTimeout(() => setPicking(true))
  const touch = matchMedia('(pointer: coarse)').matches
  const on: OnMessage = { message: m, canWrite, touch, actions, pick, screen }
  const react = canWrite && !m.deleted
  const inThread = !actions.reply
  const { status } = people.find((p) => p.name === m.person.name) ?? {}
  const who = m.app ? m.app.name : m.person.display_name
  const name = (
    <button
      className="tc-message__name"
      onClick={() => openPerson(m.person.name)}
      title={m.app ? `Posted for ${m.person.display_name}` : undefined}
      type="button"
    >
      {who}
    </button>
  )
  const marks = (
    <>
      {m.saved ? <Bookmark aria-label="Saved for later" className="tc-message__mark" size={16} /> : null}
      {m.reminder === null ? null : (
        <span className="tc-message__due" title={when.full(m.reminder)}>
          <Clock aria-label="Reminder" size={16} />{' '}
          {sameDay(m.reminder, Date.now())
            ? when.time(m.reminder)
            : `${when.short(m.reminder)}, ${when.time(m.reminder)}`}
        </span>
      )}
    </>
  )
  const c = m.also ? conversations.find((c) => c.id === m.conversation) : undefined
  const shownThere = c && c.kind !== 'direct' ? `#${c.title}` : 'the conversation'
  return (
    <article
      aria-label={`${who}, ${when.time(m.at)}`}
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
      {m.pinned && !m.deleted ? (
        <div className="tc-message__pinned" title={`Pinned by ${m.pinned.display_name}`}>
          <Pin size={16} />
          <span>Pinned by {firstName(m.pinned, me?.name)}</span>
        </div>
      ) : null}
      <div className="tc-message__left">
        {grouped || m.me ? (
          <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
            {when.time(m.at).replace(/\s*[ap]\.?m\.?$/i, '')}
          </time>
        ) : (
          // The name beside it does the same: one stop for the keyboard, not two.
          <button aria-hidden onClick={() => openPerson(m.person.name)} tabIndex={-1} type="button">
            {m.app ? (
              <Tile>
                <span className="tc-tile__emoji">{m.app.icon}</span>
              </Tile>
            ) : (
              <Avatar person={m.person} />
            )}
          </button>
        )}
      </div>
      <div className="tc-message__main">
        {grouped || (m.me && !m.deleted) ? null : (
          <header className="tc-message__head">
            {name}
            {status?.emoji && !m.app ? (
              <span className="tc-message__status" title={status.text}>
                {status.emoji}
              </span>
            ) : null}
            {m.app ? (
              <>
                <Badge title={`A program posted this for ${m.person.display_name}`}>app</Badge>
                <span className="tc-message__for" title={m.person.display_name}>
                  for {firstName(m.person, me?.name)}
                </span>
              </>
            ) : null}
            {m.agent && !m.app ? (
              <Badge title={`An agent wrote this for ${m.person.display_name}`}>
                <Bot size={16} /> agent
              </Badge>
            ) : null}
            <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
              {when.time(m.at)}
            </time>
            {marks}
          </header>
        )}
        {m.also && !inThread && !m.deleted ? (
          <p className="tc-message__also">
            answered in a thread:{' '}
            <button className="tc-link" onClick={() => m.thread && openThread(m.thread, m.id)} type="button">
              {plain(m.about ?? '') || (m.about === '' ? 'a message that was deleted' : 'open it')}
            </button>
          </p>
        ) : null}
        {m.deleted ? (
          <p className="tc-message__gone">This message was deleted</p>
        ) : (
          <>
            {m.me ? (
              <div className="tc-text tc-text--me">
                {name} <Line text={m.text} /> {marks}
              </div>
            ) : (m.forward?.note ?? m.text) ? (
              <Text text={m.forward?.note ?? m.text} />
            ) : null}
            {m.forward ? <ForwardCard message={m} /> : <Files message={m} />}
            <Previews canWrite={canWrite} message={m} />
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
        {m.also && inThread && !m.deleted ? <span className="tc-message__note">Also sent to {shownThere}</span> : null}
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
            <span className="tc-replies__when">
              Last {when.short(m.replies.last_at).replace('Yesterday', 'yesterday')}
            </span>
          </button>
        ) : null}
      </div>
      {sent ? (
        <div className="tc-message__tools">
          {react ? (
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
          {barOf(on).map((a) => {
            const Icon = a.icon(m)
            return (
              <IconButton aria-pressed={a.on?.(m)} key={a.id} label={labelOf(a, m)} onClick={() => a.run(on)} size="sm">
                <Icon size={16} />
              </IconButton>
            )
          })}
          <DropdownMenu onOpenChange={setMenu} open={menu}>
            <DropdownMenuTrigger aria-label="More about this message" className="tc-tool tc-tool--more">
              <Ellipsis size={16} />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="tc-menu">
              {/* A finger cannot rest on a message to see when it was written. */}
              <p className="tc-menu__when">{when.full(m.at)}</p>
              {react && touch ? (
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
              {menuOf(on).map((group, i) => (
                <Fragment key={group[0].group}>
                  {i > 0 ? <DropdownMenuSeparator /> : null}
                  {group.map((a) => (
                    <Entry
                      action={a}
                      key={a.id}
                      on={on}
                      onDone={() => setMenu(false)}
                      onPickTime={() => setTimeout(() => setReminding(true))}
                    />
                  ))}
                </Fragment>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      ) : null}
      {reminding ? (
        <PickTime
          button="Remind me"
          busyButton="Setting…"
          onChoose={({ at }) => model.call('reminder::add', { message: m.id, at })}
          onClose={() => setReminding(false)}
          purpose="remind"
          says={(words) => `You are reminded ${words}.`}
          title="Remind me of this message"
        />
      ) : null}
    </article>
  )
})

function Entry({
  action: a,
  on,
  onDone,
  onPickTime,
}: {
  action: MessageAction
  on: OnMessage
  onDone: () => void
  onPickTime: () => void
}) {
  const [done, setDone] = useState(false)
  const { done: said } = a
  const { message: m, screen } = on
  const Icon = a.icon(m)
  const label = labelOf(a, m)
  if (a.moments && m.reminder === null) {
    return (
      <DropdownMenuSub>
        <DropdownMenuSubTrigger>
          <Icon size={16} /> {label}
        </DropdownMenuSubTrigger>
        <DropdownMenuSubContent className="tc-menu tc-menu--sub">
          <WhenItems
            onChoose={(moment) =>
              moment && void screen.act(() => screen.model.call('reminder::add', { message: m.id, at: moment.at }))
            }
            onPick={onPickTime}
            purpose="remind"
          />
        </DropdownMenuSubContent>
      </DropdownMenuSub>
    )
  }
  if (!said) {
    return (
      <DropdownMenuItem onSelect={() => a.run(on)}>
        <Icon size={16} /> {label}
      </DropdownMenuItem>
    )
  }
  return (
    <DropdownMenuItem
      closeOnClick={false}
      onSelect={async () => {
        if (!(await a.run(on))) return
        setDone(true)
        setTimeout(() => {
          setDone(false)
          onDone()
        }, 900)
      }}
    >
      {done ? <Check size={16} /> : <Icon size={16} />} {done ? said : label}
    </DropdownMenuItem>
  )
}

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
