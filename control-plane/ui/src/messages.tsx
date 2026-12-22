/**
 * Received messages in the Console (design/mensagens.md §1): the round avatar with the channel on it, the message
 * row, the "Messages" part of Needs you, the Messages view grouped by person, project or channel, the folded
 * "Other messages" and the project picker. The machine's thread is read by `control-plane::messages::thread`
 * and every action goes through `attention::respond` on the item (A24 to A30).
 */

import {
  Badge,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Popover,
  PopoverContent,
  PopoverTrigger,
  SearchField,
  SegmentedControl,
  StatusDot,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Avatar } from '@iii-dev/native-ui-web/parts'
import { Ban, Bot, Check, ChevronDown, ChevronRight, Ellipsis, ExternalLink, Folder, Hash, LoaderCircle, Mail, MessageCircle, Reply, Send, ShieldAlert, Sparkles, X } from '@iii-workers/icons'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import type { Host } from '@iii-dev/console-ui'
import { fetchThread, respond } from './api'
import { channelWord } from './company'
import { Button, DropdownMenuItem } from './held'
import {
  AGENT_ANSWER_NOTE,
  GROUP_BY,
  type GroupBy,
  groupMessages,
  howWords,
  initialOf,
  isMessageChannel,
  isAccepted,
  isMessageItem,
  isRefusal,
  type MessageGroup,
  type MessageRowModel,
  messageRow,
  type PersonRow,
  UNLINKED_NEEDS_YOU,
  refusalCode,
  refusalWords,
  threadIdOf,
} from './model-messages'
import type { ActivitySummary, AttentionItem, ProjectRow, ThreadAnswer } from './types'
import { Age } from './ui'

export const CHANNEL_ICON = { slack: Hash, email: Mail, whatsapp: MessageCircle, telegram: Send } as const

export function ChannelGlyph({ channel }: { channel: string | null }) {
  const Icon = isMessageChannel(channel) ? CHANNEL_ICON[channel] : Send
  return <Icon size={16} aria-hidden="true" />
}

/** A person: a round initial, the channel's badge at the bottom right, and an amber dot while they wait. */
export function PersonAvatar({ name, channel, waiting = false, pulse = false, size = 28 }: { name: string; channel: string | null; waiting?: boolean; pulse?: boolean; size?: 22 | 28 | 32 | 36 }) {
  const Icon = isMessageChannel(channel) ? CHANNEL_ICON[channel] : null
  return (
    <span className="cp-ms-av">
      <Avatar
        name={name}
        size={size}
        aria-label={`${name}${channel ? ` on ${channelWord(channel)}` : ''}${waiting ? ', waits for you' : ''}`}
        icon={<span style={{ fontSize: Math.max(11, Math.round(size * 0.38)) }}>{initialOf(name)}</span>}
        color="var(--color-ink-ghost)"
        textColor="var(--color-ink)"
        badge={
          Icon && size > 22 ? (
            <span className="cp-ms-av-ch">
              <Icon size={16} />
            </span>
          ) : null
        }
      />
      {waiting && (
        <span className="cp-ms-av-dot" aria-hidden="true">
          <StatusDot tone="warn" pulse={pulse} />
        </span>
      )}
    </span>
  )
}

// --- the threads the rows read ------------------------------------------------------------------------

/** The thread of each message item, read once per item. A thread that cannot be read leaves the row on what the item says. */
export function useMessageThreads(host: Host, items: readonly AttentionItem[]): ReadonlyMap<string, ThreadAnswer> {
  const [threads, setThreads] = useState<ReadonlyMap<string, ThreadAnswer>>(new Map())
  const asked = useRef<Map<string, number | null>>(new Map())
  const key = items.map((i) => `${i.id}:${i.created_at ?? ''}`).join('|')
  useEffect(() => {
    let stale = false
    for (const item of items) {
      const id = threadIdOf(item)
      if (!id || asked.current.get(item.id) === item.created_at) continue
      asked.current.set(item.id, item.created_at)
      fetchThread(host.iii, id)
        .then((t) => !stale && setThreads((m) => new Map(m).set(item.id, t)))
        .catch(() => undefined)
    }
    return () => {
      stale = true
      // A cleanup that cancels the read lets the next pass ask again.
      for (const item of items) if (!threads.has(item.id)) asked.current.delete(item.id)
    }
    // biome-ignore lint/correctness/useExhaustiveDependencies: the key stands for the items
  }, [host, key])
  return threads
}

/** The rows of the open message items: the item, its activity and its thread read together. */
export function useMessageRows(host: Host, attention: readonly AttentionItem[], activities: readonly ActivitySummary[], projectName: (id: string | null) => string | null): MessageRowModel[] {
  const items = useMemo(() => attention.filter(isMessageItem), [attention])
  const threads = useMessageThreads(host, items)
  return useMemo(() => {
    const byId = new Map(activities.map((a) => [a.id, a]))
    return items.map((i) => messageRow(i, i.activity_id ? (byId.get(i.activity_id) ?? null) : null, threads.get(i.id) ?? null, projectName))
  }, [items, activities, threads, projectName])
}

// --- the project picker (3.3) ------------------------------------------------------------------------------------

export interface PickerProps {
  projects: readonly ProjectRow[]
  /** The project it is in now (the agent's guess comes first when that is how it was linked). */
  current: { id: string; name: string; how?: { by: string; ref?: string | null } | null } | null
  /** "What is this message about?" from the row, "Move this message to" from Change. */
  title: string
  /** Picking a project, or null for "Not about a project". */
  onPick: (projectId: string | null) => void
  trigger: ReactNode
  triggerClass?: string
  triggerLabel: string
  disabled?: boolean
  /** Lets a menu open this picker by clicking its trigger. */
  dataPicker?: string
}

/** The list of projects, 330 wide: the current one first with its reason, "Not about a project" last. */
export function ProjectPicker({ projects, current, title, onPick, trigger, triggerClass, triggerLabel, disabled, dataPicker }: PickerProps) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const ordered = useMemo(() => {
    const q = query.trim().toLowerCase()
    const list = projects.filter((p) => !q || (p.name || p.id).toLowerCase().includes(q))
    return [...list.filter((p) => p.id === current?.id), ...list.filter((p) => p.id !== current?.id)]
  }, [projects, current, query])
  const pick = (id: string | null) => {
    setOpen(false)
    setQuery('')
    onPick(id)
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger render={<button type="button" className={triggerClass} aria-label={triggerLabel} disabled={disabled} data-picker={dataPicker} />}>{trigger}</PopoverTrigger>
      <PopoverContent align="end" className="cp-ms-pick">
        <p className="cp-ms-pick-t">{title}</p>
        <SearchField aria-label="Find a project" placeholder="Find a project" value={query} onChange={setQuery} />
        <ul className="cp-ms-pick-l" aria-label="Projects">
          {ordered.map((p) => {
            const isCurrent = p.id === current?.id
            const why = isCurrent ? (howWords(current?.how) ?? 'It is about this one now') : 'On this machine'
            return (
              <li key={p.id}>
                <button type="button" className="cp-ms-pick-o" onClick={() => pick(p.id)}>
                  <span className="cp-ms-mark is-sm" aria-hidden="true">
                    {initialOf(p.name || p.id)}
                  </span>
                  <span className="cp-ms-pick-x">
                    <span className="cp-ui-weight cp-ui-trunc">{p.name || p.id}</span>
                    <span className="cp-ui-meta cp-ui-trunc">{why}</span>
                  </span>
                  {isCurrent && <Check size={16} aria-label="Current" />}
                </button>
              </li>
            )
          })}
          {ordered.length === 0 && <li className="cp-ui-meta cp-ms-pick-e">No project matches.</li>}
        </ul>
        <div className="cp-ms-pick-sep" />
        <button type="button" className="cp-ms-pick-o" onClick={() => pick(null)}>
          <span className="cp-ms-pick-ic" aria-hidden="true">
            <Ban size={16} />
          </span>
          <span className="cp-ms-pick-x">
            <span className="cp-ui-weight">Not about a project</span>
            <span className="cp-ui-meta">Answer without a project's context</span>
          </span>
        </button>
        <p className="cp-ms-pick-f cp-ui-meta">The brief and the context come from the project you pick.</p>
      </PopoverContent>
    </Popover>
  )
}

// --- the row (1.2) ---------------------------------------------------------------------------------------------------

/** What a row asks of the page. */
export interface MessageHandlers {
  host: Host
  projects: readonly ProjectRow[]
  /** Open the message screen; `draft` starts with the agent already drafting. */
  onOpenMessage: (row: MessageRowModel, how: 'reply' | 'draft') => void
  /** "Open in Slack": the thread in the channel itself. */
  onOpenChannel: (row: MessageRowModel) => void
  onChanged: () => void
  /** The channel's worker is disconnected: Reply is off, Open in <channel> stays. */
  channelDown?: (channel: string | null) => boolean
}

type Phase = 'rest' | 'busy' | 'done' | 'leaving'

export function MessageRow({ row, handlers, narrow, now, nameCount, indent, lead }: { row: MessageRowModel | PersonRow; handlers: MessageHandlers; narrow: boolean; now: number; nameCount?: boolean; indent?: boolean; lead?: 'avatar' | 'channel' }) {
  const [phase, setPhase] = useState<Phase>('rest')
  const [problem, setProblem] = useState<string | null>(null)
  const [note, setNote] = useState<string | null>(null)
  const timers = useRef<number[]>([])
  useEffect(() => () => timers.current.forEach((t) => window.clearTimeout(t)), [])
  const down = handlers.channelDown?.(row.channel) ?? false
  const run = async (action: string, input?: unknown) => {
    setProblem(null)
    setNote(null)
    setPhase('busy')
    try {
      const answer = await respond(handlers.host.iii, row.itemId, action, input)
      if (isAccepted(answer)) {
        // The agent took it and sends when it is done: the item closes then, and the row goes with it.
        setPhase('rest')
        setNote(action === 'agent_reply' ? `The agent is answering. It sends in ${channelWord(row.channel ?? '')} when it is done.` : 'The agent is drafting. Open the message to read it.')
        return
      }
      if (!isRefusal(answer)) {
        if (action === 'move') {
          setPhase('rest')
          handlers.onChanged()
          return
        }
        setPhase('done')
        timers.current.push(window.setTimeout(() => setPhase('leaving'), 1500), window.setTimeout(() => handlers.onChanged(), 1720))
      } else {
        setPhase('rest')
        const code = refusalCode(answer)
        setProblem(code ? refusalWords(code, row.channel).detail : answer.message || 'It was not applied. Nothing was sent.')
      }
    } catch (cause) {
      setPhase('rest')
      setProblem(errorMessage(cause))
    }
  }
  const age = <Age at={row.at} />
  const channelName = row.channel ? channelWord(row.channel) : 'the channel'
  // An unlinked message does not count as waiting (Q13 a), so it carries no waits dot.
  const waitingNow = (phase === 'rest' || phase === 'busy') && (UNLINKED_NEEDS_YOU || row.project != null)
  const projectChip = (
    <ProjectPicker
      projects={handlers.projects}
      current={row.project ? { id: row.project.id, name: row.project.name } : null}
      title="What is this message about?"
      triggerLabel={row.project ? `Project: ${row.project.name}. Change it` : 'Which project?'}
      triggerClass={`cp-ms-chip ${row.project ? '' : 'is-ask'}`}
      onPick={(id) => void run('move', { project_id: id })}
      disabled={phase !== 'rest'}
      dataPicker={row.itemId}
      trigger={
        <>
          <Folder size={16} aria-hidden="true" />
          <span className="cp-ui-trunc">{row.project ? row.project.name : 'Which project?'}</span>
        </>
      }
    />
  )
  const menu = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label={`More actions for ${row.who}`} size="sm" variant="ghost" disabled={phase !== 'rest'}>
          <Ellipsis size={16} />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="cp-ms-menu">
        <DropdownMenuItem acts disabled={down} onSelect={() => void run('agent_reply')}>
          <Bot size={16} />
          <span className="cp-ms-mi">
            <span>Let the agent answer</span>
            <span className="cp-ui-meta">{AGENT_ANSWER_NOTE}</span>
          </span>
        </DropdownMenuItem>
        <DropdownMenuItem acts onSelect={() => document.querySelector<HTMLButtonElement>(`[data-picker="${row.itemId}"]`)?.click()}>
          <Folder size={16} />
          <span className="cp-ms-mi">
            <span>Change project</span>
            <span className="cp-ui-meta">{row.project ? `Now: ${row.project.name}` : 'Now: none yet'}</span>
          </span>
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => handlers.onOpenChannel(row)}>
          <ExternalLink size={16} />
          <span className="cp-ms-mi">
            <span>Open in {channelName}</span>
            <span className="cp-ui-meta">{row.channel === 'slack' && row.where.startsWith('#') ? `The thread in ${row.where}` : `The conversation in ${channelName}`}</span>
          </span>
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuItem acts onSelect={() => void run('dismiss')}>
          <X size={16} />
          <span className="cp-ms-mi">
            <span>Dismiss</span>
            <span className="cp-ui-meta">Leaves Needs you; nothing is sent</span>
          </span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const answered = phase === 'done' || phase === 'leaving'
  const open = () => handlers.onOpenMessage(row, 'reply')
  const buttons = answered ? (
    <Badge variant="ok">Done</Badge>
  ) : row.risk ? (
    <>
      <Button size="sm" variant="secondary" disabled={phase === 'busy'} onClick={open}>
        Read
      </Button>
      {menu}
    </>
  ) : (
    <>
      <Button size="sm" variant="secondary" disabled={phase === 'busy' || down} onClick={open}>
        {phase === 'busy' ? <LoaderCircle size={16} className="iii-ui-spin" /> : <Reply size={16} />}
        Reply
      </Button>
      <Button acts size="sm" variant="ghost" disabled={phase === 'busy' || down} onClick={() => handlers.onOpenMessage(row, 'draft')}>
        <Sparkles size={16} />
        Draft
      </Button>
      {menu}
    </>
  )
  const names = (
    <>
      {row.who}
      {nameCount && row.count > 1 && <span className="cp-ui-faint"> · {row.count}</span>}
    </>
  )
  const notes = (
    <>
      {down && (
        <p className="cp-ms-note is-warn">
          {channelWord(row.channel ?? '')} is disconnected, so this can't be answered from here. <button type="button" className="cp-wk-link" onClick={() => handlers.onOpenChannel(row)}>Open in {channelName}</button>
        </p>
      )}
      {problem && <p className="cp-ms-note is-alert">{problem}</p>}
      {note && <p className="cp-ms-note is-warn">{note}</p>}
    </>
  )
  const props = { role: 'listitem', 'data-row': '', 'data-key': `msg:${row.itemId}`, tabIndex: -1 } as const
  if (narrow) {
    // One line of each, and one button: the message's own screen has the rest.
    return (
      <div {...props} className={`cp-ms-row is-narrow ${phase === 'leaving' ? 'is-leaving' : ''}`}>
        <div className="cp-wk-need-ph">
          <PersonAvatar name={row.who} channel={row.channel} waiting={waitingNow} size={36} />
          <button type="button" className="cp-wk-need-x" onClick={open}>
            <span className="cp-wk-need-x1">
              <b>{names}</b> <span>
                {row.project?.name ?? row.where} · {age}
              </span>
            </span>
            <span className="cp-wk-need-x2">{row.firstLine ? `“${row.firstLine}”` : row.where}</span>
            {row.risk && (
              <span className={`cp-ms-risk is-${row.risk.tone}`}>
                <ShieldAlert size={16} aria-hidden="true" />
                {row.risk.short}
              </span>
            )}
          </button>
          <span className="cp-wk-need-a">
            {answered ? (
              <Badge variant="ok">Done</Badge>
            ) : row.project ? (
              <Button size="lg" className="cp-wk-t44" variant="secondary" disabled={phase === 'busy' || (down && !row.risk)} onClick={open}>
                {row.risk ? 'Read' : 'Reply'}
              </Button>
            ) : (
              projectChip
            )}
          </span>
        </div>
        {notes}
      </div>
    )
  }
  return (
    <div {...props} className={`cp-ms-row ${indent ? 'is-indent' : ''} ${phase === 'leaving' ? 'is-leaving' : ''}`}>
      <div className="cp-ms-l1">
        {lead === 'channel' ? <PersonAvatar name={row.who} channel={null} size={22} /> : <PersonAvatar name={row.who} channel={row.channel} waiting={waitingNow} pulse={waitingNow} size={indent ? 22 : 32} />}
        <span className="cp-ms-who">
          <b>{names}</b>
          <span className="cp-ui-faint cp-ms-where">{row.where}</span>
        </span>
        {row.firstLine && (
          <button type="button" className="cp-ms-quote" onClick={open} title={row.firstLine}>
            <span className="cp-ui-trunc">“{row.firstLine}”</span>
          </button>
        )}
        {row.risk && (
          <button type="button" className={`cp-ms-risk is-${row.risk.tone}`} onClick={open}>
            <ShieldAlert size={16} aria-hidden="true" />
            {row.risk.long}
          </button>
        )}
        <span className="cp-ms-r">
          {projectChip}
          <span className="cp-wk-age">{age}</span>
        </span>
        <span className="cp-wk-need-a">{buttons}</span>
      </div>
      {notes}
    </div>
  )
}

// --- the Messages view (1.4) ------------------------------------------------------------------------------------------------

export function GroupHeader({ g, by }: { g: MessageGroup; by: GroupBy }) {
  return (
    <div className="cp-ms-gh">
      {by === 'person' ? (
        <PersonAvatar name={g.title} channel={g.channel} waiting pulse={false} size={28} />
      ) : by === 'channel' ? (
        <span className="cp-ms-mark" aria-hidden="true">
          <ChannelGlyph channel={g.channel} />
        </span>
      ) : (
        <span className="cp-ms-mark" aria-hidden="true">
          {g.noProject ? <Ban size={16} /> : initialOf(g.title)}
        </span>
      )}
      <span className="cp-ms-gt">
        <span className="cp-ui-weight">{g.title}</span>
        <span className="cp-ui-meta">{g.sub}</span>
      </span>
    </div>
  )
}

export function MessagesView({ rows, by, onBy, handlers, narrow, now, other }: { rows: MessageRowModel[]; by: GroupBy; onBy: (by: GroupBy) => void; handlers: MessageHandlers; narrow: boolean; now: number; other: ReactNode }) {
  const groups = useMemo(() => groupMessages(rows, by), [rows, by])
  return (
    <>
      <section className="cp-wk-needs is-waiting" aria-label="Messages">
        <div className="cp-wk-needs-h">
          <span>Messages</span>
          <span className="cp-wk-needs-n">{rows.length}</span>
          {!narrow && (
            <span className="cp-ui-sp cp-ms-by">
              <span className="cp-ui-meta">Group by</span>
              <SegmentedControl<GroupBy> aria-label="Group by" variant="radio" value={by} onChange={onBy} options={GROUP_BY.map((g) => ({ value: g.value, label: g.label, icon: false as const }))} />
            </span>
          )}
        </div>
        <div className="cp-wk-needs-b" role="list" aria-label="Messages">
          {groups.map((g) => (
            <div key={g.key} className="cp-ms-g">
              <GroupHeader g={g} by={by} />
              {g.rows.map((r) => (
                <MessageRow key={r.itemId} row={r} handlers={handlers} narrow={narrow} now={now} indent lead={by === 'channel' ? 'avatar' : by === 'person' ? 'channel' : 'avatar'} />
              ))}
            </div>
          ))}
          {rows.length === 0 && <p className="cp-ui-meta cp-ms-empty">No message waits for you.</p>}
        </div>
      </section>
      {other}
    </>
  )
}

/** The messages no project holds (Q13 a): folded, out of the counts, each with Change project. */
export function OtherMessages({ rows, handlers, narrow, now }: { rows: MessageRowModel[]; handlers: MessageHandlers; narrow: boolean; now: number }) {
  const [open, setOpen] = useState(false)
  if (rows.length === 0) return null
  return (
    <section className="cp-wk-panel" aria-label="Other messages">
      <div className="cp-wk-ph">
        <button type="button" className="cp-wk-ph-t" data-row="" data-key="msg:other" tabIndex={-1} aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="cp-wk-pname">Other messages</span>
        </button>
        <Badge variant="default">{rows.length}</Badge>
        {!narrow && <span className="cp-ui-meta cp-ms-sub">Not about a project yet. They don't count as waiting; pick a project to move one.</span>}
      </div>
      {open && (
        <div className="cp-wk-needs-b" role="list" aria-label="Other messages">
          {rows.map((r) => (
            <MessageRow key={r.itemId} row={r} handlers={handlers} narrow={narrow} now={now} />
          ))}
        </div>
      )}
    </section>
  )
}
