import {
  DropdownMenu,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Toggle,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@iii-dev/console-ui'
import { Check, CircleAlert, Clock, Ellipsis, Flag, ShieldAlert } from '@iii-workers/icons'
import { Fragment, memo, type ReactNode, useEffect, useRef, useState } from 'react'
import type { Message, PersonRef, Reaction } from './api'
import { ActButton, AgentFace, Avatar, namesOf, useWhen } from './bits'
import { Glyph } from './custom'
import { labelOf as emojiLabel, FEW } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { useEmoji } from './every-emoji'
import { Files } from './files'
import { ForwardQuote } from './forward'
import { Happened } from './happened'
import { Menu } from './menu'
import {
  barOf,
  comesBack,
  labelOf,
  type MessageAction,
  type MessageActions,
  menuOf,
  type OnMessage,
} from './message-actions'
import { sameDay } from './order'
import { plain } from './plain'
import { Previews } from './previews'
import { QuestionCard } from './question'
import { RemindMenu } from './remind'
import { Line, Text } from './rich'
import { useScreen } from './screen'
import { shortNames } from './short'
import { firstName } from './telling'
import { ThingCards } from './things'
import { Voice } from './voice'

/** What a message is answered with most, one press away. All others are in its menu. */
const FIRST = ['👍', '🎉', '👀']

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
  const short = (p: PersonRef) => shortNames(people).get(p.name) ?? firstName(p.display_name)
  const when = useWhen()
  const [menu, setMenu] = useState(false)
  const [picking, setPicking] = useState(false)
  const press = useLongPress(() => setMenu(true))
  const doubt = m.doubt ? (
    <p className="tc-message__doubt">
      <ShieldAlert size={16} /> {DOUBTS[m.doubt]}
    </p>
  ) : null
  if (m.happened) return <Happened doubt={doubt} message={m} />
  // Of one that was deleted, what stands under it can still be linked.
  const sent = m.seq > 0 && (!m.deleted || m.replies !== null)
  const waiting = m.sending === 'waiting'
  // Once the menu is away: it would take the focus back.
  const pick = () => setTimeout(() => setPicking(true))
  const touch = matchMedia('(pointer: coarse)').matches
  const on: OnMessage = { message: m, canWrite, actions, pick, screen }
  const react = canWrite && !m.deleted
  const reacted = (emoji: string) => m.reactions.some((r) => r.emoji === emoji && r.mine)
  const toggle = (emoji: string) => actions.react(m, emoji, !reacted(emoji))
  const inThread = !actions.reply
  const { status } = people.find((p) => p.name === m.person.name) ?? {}
  const who = m.app ? m.app.name : m.person.display_name
  // One that is pinned says so beside the name, also under one of the same person.
  const under = grouped && !(m.pinned && !m.deleted)
  // A program may have an emoji of its own. The robot is what stands there when it gave none.
  const emoji = m.app ? (m.app.icon === '🤖' ? null : m.app.icon) : status?.emoji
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
      {m.saved ? <Flag aria-label="Saved for later" className="tc-message__mark" size={16} /> : null}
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
      data-grouped={under ? '' : undefined}
      data-highlighted={highlighted ? '' : undefined}
      data-mentions={m.mentions_me && !m.mine && !m.deleted ? '' : undefined}
      data-message={m.id}
      data-open={menu || picking ? '' : undefined}
      data-waiting={m.seq === 0 && waiting ? '' : undefined}
      tabIndex={-1}
      {...(sent ? press : {})}
    >
      <div className="tc-message__left">
        {under || m.me ? (
          <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
            {when.time(m.at).replace(/\s*[ap]\.?m\.?$/i, '')}
          </time>
        ) : (
          // The name beside it does the same: one stop for the keyboard, not two.
          <button aria-hidden onClick={() => openPerson(m.person.name)} tabIndex={-1} type="button">
            {m.app ? <AgentFace /> : <Avatar person={m.person} />}
          </button>
        )}
      </div>
      <div className="tc-message__main">
        {under || (m.me && !m.deleted) ? null : (
          <header className="tc-message__head">
            {name}
            {emoji ? (
              <span className="tc-message__status" title={m.app ? undefined : status?.text}>
                <Glyph emoji={emoji} />
              </span>
            ) : null}
            {m.app ? (
              <span className="tc-message__tag" title={`A program posted this for ${m.person.display_name}`}>
                app, for {short(m.person)}
              </span>
            ) : m.agent ? (
              <span className="tc-message__tag" title={`An agent wrote this for ${m.person.display_name}`}>
                by an agent
              </span>
            ) : null}
            {m.pinned && !m.deleted ? (
              <span className="tc-message__tag" title={`Pinned by ${m.pinned.display_name}`}>
                Pinned by {short(m.pinned)}
              </span>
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
            {m.forward ? <ForwardQuote message={m} /> : null}
            {m.me ? (
              <div className="tc-text tc-text--me">
                {name} <Line text={m.said} /> {marks}
              </div>
            ) : (m.forward?.note ?? m.said) ? (
              <Text text={m.forward?.note ?? m.said} />
            ) : null}
            <QuestionCard canWrite={canWrite} message={m} />
            {m.voice ? <Voice message={m} voice={m.voice} /> : null}
            <ThingCards things={m.things} />
            <Files message={m} />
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
                {comesBack(m) ? (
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
                <Avatar key={p.name} person={p} size="xs" />
              ))}
            </span>
            <strong>
              {m.replies.count} {m.replies.count === 1 ? 'reply' : 'replies'}
            </strong>
            {m.replies.unread > 0 ? <span className="tc-count">{m.replies.unread} new</span> : null}
            <span className="tc-replies__when">
              Last one {when.short(m.replies.last_at).replace('Yesterday', 'yesterday')}
            </span>
          </button>
        ) : null}
      </div>
      {sent ? (
        <div className="tc-message__tools">
          {react && !touch
            ? FIRST.map((emoji) => (
                <button
                  aria-label={`React with ${emojiLabel(emoji, FEW)}`}
                  aria-pressed={reacted(emoji)}
                  className="tc-tool tc-tool--quick"
                  key={emoji}
                  onClick={() => toggle(emoji)}
                  type="button"
                >
                  {emoji}
                </button>
              ))
            : null}
          {react ? (
            // The menu asks for it: it opens where the menu was.
            <EmojiPicker
              onOpenChange={setPicking}
              onPick={toggle}
              open={picking}
              trigger={<button aria-hidden className="tc-tool--react" tabIndex={-1} type="button" />}
            />
          ) : null}
          {barOf(on).map((a) => {
            const Icon = a.bar ?? a.icon(m)
            return (
              <IconButton className="tc-tool" key={a.id} label={labelOf(a, m)} onClick={() => a.run(on)} size="sm">
                <Icon size={17} />
              </IconButton>
            )
          })}
          <DropdownMenu onOpenChange={setMenu} open={menu}>
            <DropdownMenuTrigger aria-label="More about this message" className="tc-tool tc-tool--more">
              <Ellipsis size={17} />
            </DropdownMenuTrigger>
            <Menu align="end" className="tc-menu--message" sideOffset={12}>
              {react && touch ? (
                <div className="tc-menu__quick">
                  {FIRST.map((emoji) => (
                    <DropdownMenuItem
                      aria-label={`React with ${emojiLabel(emoji, FEW)}`}
                      key={emoji}
                      onSelect={() => toggle(emoji)}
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
                    <Entry action={a} key={a.id} on={on} onDone={() => setMenu(false)} />
                  ))}
                </Fragment>
              ))}
              {/* A finger cannot rest on a message to see when it was written. */}
              {touch ? <p className="tc-menu__when">{when.full(m.at)}</p> : null}
            </Menu>
          </DropdownMenu>
        </div>
      ) : null}
    </article>
  )
})

function Entry({ action: a, on, onDone }: { action: MessageAction; on: OnMessage; onDone: () => void }) {
  const [done, setDone] = useState(false)
  const { done: said } = a
  const { message: m } = on
  const Icon = a.icon(m)
  const label = labelOf(a, m)
  if (a.reminds) return <RemindMenu about={{ message: m.id }} at={m.reminder} />
  if (!said) {
    return (
      <DropdownMenuItem onSelect={() => a.run(on)}>
        <Icon size={18} /> {label}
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
      {done ? <Check size={18} /> : <Icon size={18} />} {done ? said : label}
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
  const known = useEmoji(useScreen().model, false)
  const people = [
    ...(r.mine ? [{ name: me ?? '', display_name: 'You' }] : []),
    ...r.people.filter((p) => p.name !== me),
  ]
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Toggle
            aria-label={`${emojiLabel(r.emoji, known)}, ${namesOf(people, 8)}`}
            className="tc-reaction"
            disabled={disabled}
            onPressedChange={onToggle}
            pressed={r.mine}
            size="sm"
            variant="outline"
          >
            <span className="tc-reaction__emoji">
              <Glyph emoji={r.emoji} />
            </span>
            <span className="tc-reaction__count">{r.people.length}</span>
          </Toggle>
        }
      />
      <TooltipContent>{namesOf(people, 8)}</TooltipContent>
    </Tooltip>
  )
}
