/**
 * Sharing › Channels and Chat from iii cloud (empresa.md §4, board C5).
 *
 * Exports, for the integrator:
 * - `<ChannelsPanel host onChannels />`: the four channels (Slack, Telegram, WhatsApp, Email) from
 *   `control-plane::channels::*`, each with its switch, expandable row, link dialog and test. Needs
 *   nothing else; it reads and refreshes itself.
 * - `<ChatFromCloudPanel host federation apply />`: the switch for the grant `chat` and the list of
 *   browsers that hold a key. `federation` is the current `Federation`; `apply(change)` is the page's
 *   `setFederation` wrapper and resolves to an error text or `null` (the `Apply` of sharing.tsx).
 */

import type { Host } from '@iii-dev/console-ui'
import {
  Badge,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  Input,
  Skeleton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorCode } from '@iii-dev/console-ui/format'
import { Ban, Check, ChevronDown, ChevronRight, Globe, Hash, LoaderCircle, Lock, Mail, MessageCircle, Plug, RefreshCw, Send } from '@iii-workers/icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { LIVE_EVENTS } from './api'
import { answerRequest, changeReceiver, connect, fetchChannels, sendTest, setChannel, unpair, whyNot } from './api-company'
import {
  activeKeys,
  ageWords,
  ASKS_SHOWN,
  asksOf,
  CHAT_FOOT,
  chatPanelState,
  errorLine,
  gatesOf,
  browserName,
  keyAction,
  keyLine,
  OPEN_BUTTON,
  OPEN_WORD,
  sendsTo,
  VOLUME_NOTE,
  ZONE,
} from './channels-model'
import {
  ALSO_DECIDES,
  CHANGE_WAY,
  CHANNELS,
  type ChannelId,
  channelLinkAction,
  channelState,
  channelStatus,
  channelSwitchEnabled,
  connectLine,
  disconnectLine,
  fingerprintText,
  KIND_CHIPS,
  lastSentLine,
  leavesFor,
  toggleChannelKind,
  untilLine,
  waitsLine,
} from './company'
import { Button, Switch } from './held'
import { useRead } from './live'
import { useSwap } from './swap'
import type { ChangeRequest, ChannelRow, ChatKey, Federation, FederationChange } from './types'

export type Apply = (change: FederationChange) => Promise<string | null>

const LABEL: Record<ChannelId, string> = { slack: 'Slack', telegram: 'Telegram', whatsapp: 'WhatsApp', email: 'Email' }
const GLYPH = { slack: Hash, telegram: Send, whatsapp: MessageCircle, email: Mail } as const
const KNOWN = CHANNELS.map((id) => ({ id, label: LABEL[id] }))
const POLL_MS = 3000

function Retry({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" variant="secondary" onClick={onClick}>
      <RefreshCw size={16} />
      Retry
    </Button>
  )
}

/** Why nothing changed, and the same ask again where it may go another way: the machine could not tell who asked, or read what it keeps. */
interface Problem {
  text: string
  again?: () => void
}
const MAY_PASS = new Set(['caller_unknown', 'database_error'])
const problemOf = (cause: unknown, again: () => void): Problem => ({ text: whyNot(cause), again: MAY_PASS.has(errorCode(cause) ?? '') ? again : undefined })

function NotChanged({ headline = "Couldn't change that", problem }: { headline?: string; problem: Problem }) {
  return <StatusPanel variant="alert" role="alert" headline={headline} detail={problem.text} action={problem.again && <Retry onClick={problem.again} />} />
}

function openWorkers(host: Host) {
  host.panels?.openScreen?.({ screen: 'workers' })
}

// --- the connect dialog ------------------------------------------------------------

/** No code: the channel's worker says where it sends. The dialog says how, and notices when it does. */
function LinkDialog({ host, channel, onClose, onChanged }: { host: Host; channel: ChannelId; onClose: () => void; onChanged: () => void }) {
  const label = LABEL[channel]
  const [account, setAccount] = useState<string | null>(null)
  const [linked, setLinked] = useState(false)
  const [error, setError] = useState<Problem | null>(null)
  const [unread, setUnread] = useState(false)
  const asked = useRef(false)

  // Its settings may already say where it sends; after a Disconnect, this is the only thing that connects it again.
  const ask = useCallback(() => {
    setError(null)
    // Who is refused would be again; anything else may pass.
    connect(host.iii, channel).then(onChanged, (cause) => setError({ text: whyNot(cause), again: errorCode(cause) === 'forbidden' ? undefined : ask }))
  }, [host, channel, onChanged])
  useEffect(() => {
    if (asked.current) return
    asked.current = true
    ask()
  }, [ask])

  useEffect(() => {
    if (linked) return
    const id = window.setInterval(() => {
      fetchChannels(host.iii)
        .then((rows) => {
          setUnread(false)
          const row = rows.find((r) => r.channel === channel)
          if (row?.sends_to) {
            setAccount(row.sends_to.label ?? row.account ?? null)
            setLinked(true)
            onChanged()
          }
        })
        .catch(() => setUnread(true))
    }, POLL_MS)
    return () => window.clearInterval(id)
  }, [host, channel, linked, onChanged])

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>{`Connect ${label}`}</DialogTitle>
        <DialogDescription>{connectLine(channel)}</DialogDescription>
        <ol className="cp-ch-steps">
          <li className="cp-ch-step is-done">
            <span className="cp-ch-n">1</span>
            <div className="cp-ch-step-x">
              <strong>{OPEN_WORD[channel]}</strong>
              <Button size="sm" variant="secondary" onClick={() => openWorkers(host)}>
                {OPEN_BUTTON[channel]}
              </Button>
            </div>
          </li>
          <li className={`cp-ch-step ${linked ? 'is-done' : ''}`}>
            <span className="cp-ch-n">{linked ? <Check size={16} /> : 2}</span>
            <div className="cp-ch-step-x">
              <strong>Connected</strong>
              <span className="cp-ui-meta" role="status">
                {linked ? `It sends to ${account ?? label}.` : error ? 'Not yet.' : unread ? "Couldn't check. Checking again…" : 'Waiting for it…'}
              </span>
            </div>
          </li>
        </ol>
        {error && !linked && <NotChanged headline={`Couldn't connect ${label}`} problem={error} />}
        <div className="cp-sh-actions">
          <Button variant={linked ? 'primary' : 'secondary'} onClick={onClose}>
            {linked ? 'Done' : 'Close'}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

// --- who asked to receive (D-81) -------------------------------------------------------

/** Those who asked, each with its answer. A refused one is still there to accept. `said`: who receives now, and what it gives, is said beside them. */
function Asks({ host, row, requests, said, onAnswered, onProblem }: { host: Host; row: ChannelRow; requests: ChangeRequest[]; said?: boolean; onAnswered: (accepted: ChangeRequest | null) => void; onProblem: (problem: Problem | null) => void }) {
  const [busy, setBusy] = useState<string | null>(null)
  const [all, setAll] = useState(false)
  const { agrees, dialog } = useSwap(host)
  const now = Date.now()
  const answer = async (request: ChangeRequest, accept: boolean, sure = !accept) => {
    let agreed = sure
    setBusy(request.id)
    onProblem(null)
    try {
      agreed ||= await agrees(request.id)
      if (!agreed) return
      await answerRequest(host.iii, request.id, accept)
      onAnswered(accept ? request : null)
    } catch (cause) {
      onProblem(problemOf(cause, () => void answer(request, accept, agreed)))
      // It may be gone, answered in Needs you: the list says what is so.
      onAnswered(null)
    } finally {
      setBusy(null)
    }
  }
  return (
    <>
      <ul className="cp-ch-asks">
        {(all ? requests : requests.slice(0, ASKS_SHOWN)).map((r) => (
          <li key={r.id} className="cp-ch-ask">
            <span className="cp-ch-text">
              <span className="cp-ch-ask-t">
                {r.by === 'config' && r.state !== 'refused' && 'Its settings now say '}
                <strong>{r.who}</strong>
                {r.state === 'refused' ? ' was refused' : r.by === 'config' ? '' : ' wants to receive what needs you'}
              </span>
              <span className="cp-ui-meta">
                {r.sender_id !== r.who && <span className="cp-ui-mono">{r.sender_id}</span>}
                {r.sender_id !== r.who && ' · '}
                {`${r.by === 'config' ? 'changed' : 'asked'} ${ageWords(now - r.asked_at)} ago`}
              </span>
              {!said && <span className="cp-ui-desc">{`${untilLine(row, r)} ${ALSO_DECIDES}`}</span>}
            </span>
            <span className="cp-ch-ask-a">
              <Button acts size="sm" variant="secondary" aria-label={`Accept ${r.who}`} disabled={busy != null} onClick={() => void answer(r, true)}>
                {busy === r.id && <LoaderCircle size={16} className="iii-ui-spin" />}
                Accept
              </Button>
              {r.state !== 'refused' && (
                <Button acts size="sm" variant="ghost" aria-label={`Refuse ${r.who}`} disabled={busy != null} onClick={() => void answer(r, false)}>
                  Refuse
                </Button>
              )}
            </span>
          </li>
        ))}
      </ul>
      {requests.length > ASKS_SHOWN && (
        <Button size="sm" variant="ghost" className="cp-ch-more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? 'Show less' : `Show all ${requests.length}`}
        </Button>
      )}
      {dialog}
    </>
  )
}

/** The person sends a channel somewhere else: the other side asks and they accept, or they write the place. */
function ChangeDialog({ host, id, row, onClose, onChanged }: { host: Host; id: ChannelId; row: ChannelRow; onClose: () => void; onChanged: () => void }) {
  const label = LABEL[id]
  const way = CHANGE_WAY[id]
  const field = useId()
  const [to, setTo] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<Problem | null>(null)
  const [done, setDone] = useState<{ from: string; to: string } | null>(null)
  const { waiting } = asksOf(row)
  const from = sendsTo(row)
  const finish = (now: string) => {
    setDone({ from, to: now })
    onChanged()
  }
  // Another place is another ask: what the last one said goes with it.
  const write = (next: string) => {
    setTo(next)
    setProblem(null)
  }
  const change = async () => {
    setBusy(true)
    setProblem(null)
    try {
      const { sends_to } = await changeReceiver(host.iii, id, to.trim())
      finish(sends_to?.label ?? to.trim())
    } catch (cause) {
      setProblem(problemOf(cause, () => void change()))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>{done ? `${label} sends to ${done.to} now` : `Change who receives on ${label}`}</DialogTitle>
        <DialogDescription>
          {done ? `What still waits for you goes there too.${done.from === done.to ? '' : ` ${done.from} gets nothing more, and can't answer.`}` : row.awaits_connect ? waitsLine(row) : `It sends to ${from} now. ${ALSO_DECIDES}`}
        </DialogDescription>
        {!done && !row.awaits_connect && (
          <>
            <section className="cp-ch-sec" aria-label="Who asks">
              {way.ask && <p className="cp-ch-p">{way.ask}</p>}
              {waiting.length > 0 ? (
                <Asks said host={host} row={row} requests={waiting} onAnswered={(r) => (r ? finish(r.who) : onChanged())} onProblem={setProblem} />
              ) : (
                way.ask && (
                  <span className="cp-ui-meta" role="status">
                    Nobody asks now. It shows here when they do.
                  </span>
                )
              )}
            </section>
            <form
              className="cp-ch-sec"
              onSubmit={(e) => {
                e.preventDefault()
                if (to.trim()) void change()
              }}
            >
              <label className="cp-ch-h4" htmlFor={field}>{way.field}</label>
              <div className="cp-ch-to">
                <Input id={field} value={to} onChange={write} placeholder={way.example} aria-describedby={`${field}-hint`} disabled={busy} />
                <Button acts type="submit" variant="primary" disabled={busy || !to.trim()}>
                  {busy ? 'Changing…' : 'Change'}
                </Button>
              </div>
              <span id={`${field}-hint`} className="cp-ui-meta">
                {way.hint}
              </span>
            </form>
            {problem && <NotChanged headline="Nothing changed" problem={problem} />}
          </>
        )}
        <div className="cp-sh-actions">
          <Button variant={done ? 'primary' : 'secondary'} onClick={onClose}>
            {done ? 'Done' : 'Close'}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

// --- one channel ---------------------------------------------------------------------

function Chips({ items, kind }: { items: { label: string; on?: boolean; struck?: boolean; lock?: boolean }[]; kind: string }) {
  return (
    <ul className="cp-sh-chips" aria-label={kind}>
      {items.map((c) => (
        <li key={c.label} className={`cp-ui-token ${c.struck ? 'is-struck' : ''}`}>
          {c.lock && <Lock size={16} />}
          {c.label}
        </li>
      ))}
    </ul>
  )
}

function ChannelItem({
  host,
  id,
  row,
  open,
  onToggle,
  onChanged,
  onLink,
  onChange,
}: {
  host: Host
  id: ChannelId
  row: ChannelRow | undefined
  open: boolean
  onToggle: () => void
  onChanged: () => void
  onLink: () => void
  onChange: () => void
}) {
  const label = LABEL[id]
  const Glyph = GLYPH[id]
  const { confirm, dialog } = useConfirm()
  const state = channelState(row)
  const linkAction = channelLinkAction(state)
  const [error, setError] = useState<Problem | null>(null)
  const [testing, setTesting] = useState<'idle' | 'busy' | 'sent'>('idle')
  const run = async (change: { enabled?: boolean; kinds?: string[] }) => {
    setError(null)
    try {
      await setChannel(host.iii, id, change)
      onChanged()
    } catch (cause) {
      setError(problemOf(cause, () => void run(change)))
    }
  }
  const test = async () => {
    setTesting('busy')
    setError(null)
    try {
      await sendTest(host.iii, id)
      setTesting('sent')
      onChanged()
    } catch (cause) {
      setTesting('idle')
      setError({ text: `${whyNot(cause)} Nothing was sent.` })
    }
  }
  const cut = async () => {
    setError(null)
    try {
      await unpair(host.iii, id)
      onChanged()
    } catch (cause) {
      setError(problemOf(cause, () => void cut()))
    }
  }
  const disconnect = async () => {
    if (await confirm({ title: `Disconnect ${label}?`, description: disconnectLine(id, waiting.some((r) => r.by !== 'config')), confirmLabel: 'Disconnect', tone: 'danger' })) await cut()
  }
  const status = state === 'error' ? errorLine(row, label) : channelStatus(row, label)
  const expandable = row != null && state !== 'not_installed'
  const leaves = leavesFor(label)
  const kinds = row?.kinds ?? []
  // One the person disconnected comes back by Connect alone: until then nobody can be accepted, nor who they had refused.
  const { waiting, refused } = asksOf(row?.awaits_connect ? undefined : row)
  const asks = { onAnswered: onChanged, onProblem: setError }
  return (
    <li className={`cp-ch-row ${open ? 'is-open' : ''}`} data-state={state}>
      <div className="cp-ch-head">
        <button type="button" className="cp-ch-main" aria-expanded={expandable ? open : undefined} disabled={!expandable} onClick={onToggle}>
          <span className="cp-ch-tile" aria-hidden="true">
            <Glyph size={16} />
          </span>
          <span className="cp-ch-text">
            <strong>{label}</strong>
            <span className="cp-ui-meta">{status}</span>
          </span>
          {expandable && (open ? <ChevronDown size={16} /> : <ChevronRight size={16} />)}
        </button>
        {linkAction === 'link' && (
          <Button size="sm" variant="secondary" onClick={onLink}>
            Connect…
          </Button>
        )}
        {linkAction === 'settings' && (
          <Button size="sm" variant="secondary" onClick={() => openWorkers(host)}>
            Open settings
          </Button>
        )}
        {linkAction === 'add' && (
          <Button size="sm" variant="secondary" onClick={() => openWorkers(host)}>
            How to add it
          </Button>
        )}
        <Switch acts checked={row?.enabled === true} disabled={!channelSwitchEnabled(state)} aria-label={`Send needs you to ${label}`} onChange={(e) => void run({ enabled: e.target.checked })} />
      </div>
      {row && waiting.length > 0 && <Asks host={host} row={row} requests={waiting} {...asks} />}
      {open && row && (
        <div className="cp-ch-body">
          {state === 'disconnected' && <StatusPanel variant="warn" headline={`${label}'s worker is disconnected`} detail="Nothing is sent until it's back." />}
          <section className="cp-ch-sec">
            <h4 className="cp-ch-h4">Sends to</h4>
            <div className="cp-ui-hrow">
              <span>{sendsTo(row)}</span>
              {row.sends_to && (
                <>
                  <Button size="sm" variant="secondary" disabled={state === 'disconnected'} onClick={onChange}>
                    Change…
                  </Button>
                  <Button acts size="sm" variant="ghost" onClick={() => void disconnect()}>
                    Disconnect
                  </Button>
                </>
              )}
            </div>
            <p className="cp-ui-desc">{row.sends_to ? ALSO_DECIDES : waitsLine(row)}</p>
          </section>
          {refused.length > 0 && (
            <section className="cp-ch-sec">
              <h4 className="cp-ch-h4">Refused</h4>
              <Asks said host={host} row={row} requests={refused} {...asks} />
            </section>
          )}
          <section className="cp-ch-sec">
            <h4 className="cp-ch-h4">What it sends</h4>
            <ul className="cp-sh-chips" aria-label="Kinds it sends">
              {KIND_CHIPS.map((k) => (
                <li key={k.id}>
                  <button type="button" className="cp-ui-token cp-ch-toggle" aria-pressed={kinds.includes(k.id)} onClick={() => void run({ kinds: toggleChannelKind(kinds, k.id) })}>
                    {kinds.includes(k.id) && <Check size={16} />}
                    {k.label}
                  </button>
                </li>
              ))}
            </ul>
          </section>
          <section className="cp-ch-sec">
            <h4 className="cp-ch-h4">{leaves.title}</h4>
            <ul className="cp-sh-chips" aria-label={leaves.title}>
              {leaves.who.map((w) => (
                <li key={w} className="cp-ui-token">
                  {w}
                </li>
              ))}
              <li className={`cp-ui-token ${leaves.question.on ? '' : 'is-struck'}`}>{leaves.question.label}</li>
              {leaves.never.map((w) => (
                <li key={w} className="cp-ui-token is-struck is-masked">
                  <Lock size={16} />
                  {w}
                </li>
              ))}
            </ul>
          </section>
          <div className="cp-ui-hrow">
            <Button acts size="sm" variant="secondary" disabled={testing === 'busy' || state === 'disconnected' || !row.sends_to} onClick={() => void test()}>
              {testing === 'busy' ? 'Sending…' : 'Send a test'}
            </Button>
            <span className="cp-ui-meta" role="status">
              {testing === 'sent' ? 'Test sent.' : (lastSentLine(row, Date.now()) ?? 'Nothing sent yet')}
            </span>
          </div>
          {error && <NotChanged problem={error} />}
        </div>
      )}
      {!open && error && <NotChanged problem={error} />}
      {dialog}
    </li>
  )
}

// --- what leaves, by channel (§4.3) ------------------------------------------------------

function BoundaryDialog({ rows, onClose }: { rows: ChannelRow[]; onClose: () => void }) {
  const gates = gatesOf(rows, KNOWN)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>What leaves this machine</DialogTitle>
        <DialogDescription>Each channel is its own exit, sent by that channel's worker straight from here, never through iii cloud, and off until you turn it on.</DialogDescription>
        <div className="cp-ch-bnd">
          <section className="cp-ch-zone" aria-label="This machine">
            <h4 className="cp-ch-h4">This machine</h4>
            <ul className="cp-ch-zlist">
              <li><strong>Approval</strong><span className="cp-ui-meta">Subagent · Project · function name · Arguments masked</span></li>
              <li><strong>Question</strong><span className="cp-ui-meta">Agent session · Project · the question and its choices</span></li>
              <li><strong>Failure</strong><span className="cp-ui-meta">Workflow run · Project · step name · Logs masked</span></li>
              <li><strong>Agent waits in a terminal</strong><span className="cp-ui-meta">Claude Code · Project · what it shows masked</span></li>
            </ul>
          </section>
          <ul className="cp-ch-gates" aria-label="Gates">
            {gates.map((g) => (
              <li key={g.channel} className={`cp-ch-gate ${g.on ? 'is-on' : ''}`}>
                <span>{g.label}</span>
                <Badge variant={g.on ? 'ok' : 'default'}>{g.word}</Badge>
              </li>
            ))}
          </ul>
          <section className="cp-ch-zone" aria-label="Your channels">
            <h4 className="cp-ch-h4">Your channels · straight from here</h4>
            <ul className="cp-ch-zlist">
              {KNOWN.map(({ id, label }) => (
                <li key={id}>
                  <strong>{label}</strong>
                  <span className="cp-ui-meta">{sendsTo(rows.find((r) => r.channel === id))}</span>
                  <span className="cp-ui-meta">{ZONE[id]}</span>
                </li>
              ))}
            </ul>
            <div className="cp-sh-never">
              <span className="cp-ui-meta">Never leaves for any channel</span>
              <Chips kind="Never leaves" items={leavesFor('').never.map((label) => ({ label, lock: true }))} />
              <span className="cp-ui-meta">iii cloud never sees any of this: each channel's worker sends it from this machine.</span>
              <span className="cp-ui-meta">Your reply goes out as you, in the same conversation.</span>
            </div>
          </section>
        </div>
        <div className="cp-sh-actions">
          <Button variant="secondary" onClick={onClose}>
            Close
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

// --- the panel --------------------------------------------------------------------------------

/** `onChannels`: who receives may have changed, for what else on the page says it. */
export function ChannelsPanel({ host, onChannels }: { host: Host; onChannels?: () => void }) {
  const read = useCallback(() => fetchChannels(host.iii), [host])
  const live = useRead(host, 'channels', read, LIVE_EVENTS)
  const [open, setOpen] = useState<ChannelId | null>(null)
  const [linking, setLinking] = useState<ChannelId | null>(null)
  const [changing, setChanging] = useState<ChannelId | null>(null)
  const [leaves, setLeaves] = useState(false)
  const refresh = useRef(live.refresh)
  refresh.current = live.refresh
  const told = useRef(onChannels)
  told.current = onChannels
  const changed = useCallback(() => {
    refresh.current()
    told.current?.()
  }, [])
  const rows = live.data ?? []
  const changingRow = rows.find((r) => r.channel === changing)
  const none = live.data != null && CHANNELS.every((id) => channelState(rows.find((r) => r.channel === id)) === 'not_installed')
  const volume = rows.length > 0

  return (
    <section className="cp-ch" aria-label="Channels">
      <header className="cp-ch-top">
        <div>
          <h3 className="cp-sh-h3">Channels</h3>
          <p className="cp-ui-meta">Needs you, away from the desk</p>
        </div>
        <Button size="sm" variant="ghost" onClick={() => setLeaves(true)}>
          What leaves this machine
        </Button>
      </header>
      {live.loading && (
        <div className="cp-ch-skel" aria-busy="true">
          <Skeleton className="cp-ui-sk is-tile" />
        </div>
      )}
      {live.error && (!live.data || live.connected) && <StatusPanel variant="alert" role="alert" headline="Couldn't read the channels" detail={`${live.error} ${live.data ? 'This is what they were before.' : 'Your work keeps running.'}`} action={<Retry onClick={live.refresh} />} />}
      {none && (
        <EmptyState
          icon={Plug}
          title="No channels yet"
          description="Add the Slack, Telegram, WhatsApp or email worker to get needs you away from the desk. Each stays off until you turn it on here."
          action={{ label: 'How to add one', onClick: () => openWorkers(host) }}
          compact
        />
      )}
      {live.data && !none && (
        <ul className="cp-ch-list">
          {CHANNELS.map((id) => (
            <ChannelItem
              key={id}
              host={host}
              id={id}
              row={rows.find((r) => r.channel === id)}
              open={open === id}
              onToggle={() => setOpen(open === id ? null : id)}
              onChanged={changed}
              onLink={() => setLinking(id)}
              onChange={() => setChanging(id)}
            />
          ))}
        </ul>
      )}
      {volume && !none && (
        <p className="cp-ui-desc">
          <strong>{VOLUME_NOTE.title}.</strong> {VOLUME_NOTE.detail}
        </p>
      )}
      {linking && <LinkDialog host={host} channel={linking} onClose={() => setLinking(null)} onChanged={changed} />}
      {changing && changingRow && <ChangeDialog host={host} id={changing} row={changingRow} onClose={() => setChanging(null)} onChanged={changed} />}
      {leaves && <BoundaryDialog rows={rows} onClose={() => setLeaves(false)} />}
    </section>
  )
}

// --- Chat from iii cloud --------------------------------------------------------------------------

/** `shown`: the person came to see its browsers, so it comes into view, once. */
export function ChatFromCloudPanel({ federation: f, apply, shown, onShown }: { host?: Host; federation: Federation; apply: Apply; shown?: boolean; onShown?: () => void }) {
  const place = useRef<HTMLElement>(null)
  useEffect(() => {
    const at = place.current
    if (!shown || !at) return
    const show = () => at.scrollIntoView({ block: 'start' })
    show()
    at.focus({ preventScroll: true })
    // What is above it still loads and would push it away: it stays until that settles, or the person moves.
    const grows = new ResizeObserver(show)
    if (at.parentElement) grows.observe(at.parentElement)
    const done = () => onShown?.()
    const timer = setTimeout(done, 2000)
    const moves = ['wheel', 'touchmove', 'pointerdown', 'keydown'] as const
    for (const m of moves) addEventListener(m, done, { passive: true })
    return () => {
      grows.disconnect()
      clearTimeout(timer)
      for (const m of moves) removeEventListener(m, done)
    }
  }, [shown, onShown])
  const { confirm, dialog } = useConfirm()
  const [error, setError] = useState<Problem | null>(null)
  const state = chatPanelState(f)
  const keys = f.chat_keys ?? []
  const live = activeKeys(keys)
  const blocked = keys.filter((k) => k.blocked_at)
  const now = Date.now()
  const run = async (change: FederationChange) => {
    setError(null)
    const text = await apply(change)
    if (text) setError({ text, again: () => void run(change) })
  }
  const change = async (key: ChatKey) => {
    const { label, title, description, blocked } = keyAction(key, browserName(key, keys, Date.now()))
    if (await confirm({ title, description, confirmLabel: label, tone: blocked ? 'danger' : 'default' })) await run({ chat_key: { id: key.id, blocked } })
  }
  return (
    <section ref={place} tabIndex={-1} className="cp-ch is-place" aria-label="Chat from iii cloud">
      <header className="cp-ch-top">
        <div>
          <h3 className="cp-sh-h3">Chat from iii cloud</h3>
          <p className="cp-ui-meta">Browsers that can talk to this machine's agents</p>
        </div>
        <Switch acts checked={state === 'on'} aria-label="Chat from iii cloud" onChange={(e) => void run({ chat: e.target.checked })} />
      </header>
      {live.length === 0 && blocked.length === 0 && (
        <p className="cp-ui-desc">No browser has a key yet. The first chat from iii cloud makes one and shows it here.</p>
      )}
      {(live.length > 0 || blocked.length > 0) && (
        <ul className="cp-ch-list" aria-label="Browsers">
          {[...live, ...blocked].map((k) => (
            <li key={k.id} className={`cp-ch-row cp-ch-browser ${k.blocked_at ? 'is-blocked' : ''}`}>
              <span className="cp-ch-tile" aria-hidden="true">
                {k.blocked_at ? <Ban size={16} /> : <Globe size={16} />}
              </span>
              <span className="cp-ch-text">
                <strong>{k.label}</strong>
                <span className="cp-ui-meta cp-ui-mono">{keyLine(k, fingerprintText(k.fingerprint), now)}</span>
              </span>
              <Button acts size="sm" variant="secondary" aria-label={`${keyAction(k).label} ${browserName(k, keys, now)}`} onClick={() => void change(k)}>
                {!k.blocked_at && <Ban size={16} />}
                {keyAction(k).label}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <p className="cp-ui-desc">{CHAT_FOOT}</p>
      {error && <NotChanged problem={error} />}
      {dialog}
    </section>
  )
}

