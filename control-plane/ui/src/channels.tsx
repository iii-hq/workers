/**
 * Sharing › Channels and Chat from iii cloud (empresa.md §4, board C5).
 *
 * Exports, for the integrator:
 * - `<ChannelsPanel host />`: the four channels (Slack, Telegram, WhatsApp, Email) from
 *   `control-plane::channels::*`, each with its switch, expandable row, link dialog and test. Needs
 *   nothing else; it reads and refreshes itself.
 * - `<ChatFromCloudPanel host federation apply />`: the switch for the grant `chat` and the list of
 *   browsers that hold a key. `federation` is the current `Federation`; `apply(change)` is the page's
 *   `setFederation` wrapper and resolves to an error text or `null` (the `Apply` of sharing.tsx).
 * - `<ReviewKeyDialog fingerprint label onBlock onClose />`: "Review…" of the info item "A new browser can
 *   chat with this machine". `onBlock` runs the item's `block` action (`attention::respond`); the Needs
 *   you row owns the item.
 */

import type { Host } from '@iii-dev/console-ui'
import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  Skeleton,
  StatusPanel,
  Switch,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Ban, Check, ChevronDown, ChevronRight, Globe, Hash, KeyRound, Lock, Mail, MessageCircle, Plug, RefreshCw, Send } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { LIVE_EVENTS } from './api'
import { fetchChannels, pairStart, sendTest, setChannel, unpair } from './api-company'
import {
  activeKeys,
  CHAT_FOOT,
  chatPanelState,
  codeExpired,
  codeLine,
  emailOnlyLine,
  errorLine,
  gatesOf,
  keyLine,
  OPEN_BUTTON,
  OPEN_WORD,
  onlyOwnerLine,
  sendsTo,
  VOLUME_NOTE,
  ZONE,
} from './channels-model'
import {
  CHANNELS,
  type ChannelId,
  channelLinkAction,
  channelState,
  channelStatus,
  channelSwitchEnabled,
  fingerprintText,
  KIND_CHIPS,
  lastSentLine,
  leavesFor,
  LEVEL_SWITCH,
  levelChange,
  toggleChannelKind,
} from './company'
import { useRead } from './live'
import type { ChannelPair, ChannelRow, Federation, FederationChange } from './types'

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

function openWorkers(host: Host) {
  host.panels?.openScreen?.({ screen: 'workers' })
}

// --- the link dialog ---------------------------------------------------------------

function LinkDialog({ host, channel, onClose, onChanged }: { host: Host; channel: ChannelId; onClose: () => void; onChanged: () => void }) {
  const label = LABEL[channel]
  const [pair, setPair] = useState<ChannelPair | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [account, setAccount] = useState<string | null>(null)
  const [linked, setLinked] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    let stale = false
    setPair(null)
    setError(null)
    pairStart(host.iii, channel)
      .then((p) => !stale && setPair(p))
      .catch((cause) => !stale && setError(errorMessage(cause)))
    return () => {
      stale = true
    }
  }, [host, channel, attempt])

  // Wait for the code: the channel's worker pairs it, then the list says so.
  useEffect(() => {
    if (!pair || linked) return
    const id = window.setInterval(() => {
      setNow(Date.now())
      fetchChannels(host.iii)
        .then((rows) => {
          const row = rows.find((r) => r.channel === channel)
          if (row?.paired) {
            setAccount(row.paired.label ?? row.account ?? null)
            setLinked(true)
            onChanged()
          }
        })
        .catch(() => undefined)
    }, POLL_MS)
    return () => window.clearInterval(id)
  }, [host, channel, pair, linked, onChanged])

  const expired = pair != null && !linked && codeExpired(pair.expires_at, now)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>{`Link ${label}`}</DialogTitle>
        <DialogDescription>So that needs you reaches you, and only you can answer it.</DialogDescription>
        {error && <StatusPanel variant="alert" role="alert" headline="Couldn't make a code" detail={`${error} Nothing was linked.`} action={<Retry onClick={() => setAttempt((n) => n + 1)} />} />}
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
          <li className="cp-ch-step">
            <span className="cp-ch-n">2</span>
            <div className="cp-ch-step-x">
              <strong>Send it this code</strong>
              {pair ? (
                <>
                  <code className="cp-ch-code">{pair.code}</code>
                  <span className="cp-ui-meta">{expired ? 'This code expired. Make a new one.' : codeLine(pair.expires_at, now)}</span>
                  {expired && (
                    <Button size="sm" variant="secondary" onClick={() => setAttempt((n) => n + 1)}>
                      New code
                    </Button>
                  )}
                </>
              ) : (
                !error && <Skeleton className="cp-ui-sk" />
              )}
            </div>
          </li>
          <li className={`cp-ch-step ${linked ? 'is-done' : ''}`}>
            <span className="cp-ch-n">{linked ? <Check size={16} /> : 3}</span>
            <div className="cp-ch-step-x">
              <strong>Linked</strong>
              <span className="cp-ui-meta" role="status">
                {linked ? `Linked to ${account ?? label}. Only this account can answer.` : 'Waiting for the code…'}
              </span>
            </div>
          </li>
        </ol>
        <div className="cp-sh-actions">
          {!linked && (
            <Button variant="ghost" onClick={onClose}>
              Cancel
            </Button>
          )}
          <Button variant={linked ? 'primary' : 'secondary'} disabled={!linked} onClick={onClose}>
            Done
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
}: {
  host: Host
  id: ChannelId
  row: ChannelRow | undefined
  open: boolean
  onToggle: () => void
  onChanged: () => void
  onLink: () => void
}) {
  const label = LABEL[id]
  const Glyph = GLYPH[id]
  const state = channelState(row)
  const linkAction = channelLinkAction(state)
  const [error, setError] = useState<string | null>(null)
  const [testing, setTesting] = useState<'idle' | 'busy' | 'sent'>('idle')
  const run = async (change: { enabled?: boolean; level?: string; kinds?: string[] }) => {
    setError(null)
    try {
      await setChannel(host.iii, id, change)
      onChanged()
    } catch (cause) {
      setError(errorMessage(cause))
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
      setError(errorMessage(cause))
    }
  }
  const change = async () => {
    try {
      await unpair(host.iii, id)
      onChanged()
      onLink()
    } catch (cause) {
      setError(errorMessage(cause))
    }
  }
  const status = state === 'error' ? errorLine(row, label) : channelStatus(row, label)
  const expandable = row != null && state !== 'not_installed'
  const leaves = leavesFor(label, row?.level ?? 'notify')
  const kinds = row?.kinds ?? []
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
            Link…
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
        <Switch checked={row?.enabled === true} disabled={!channelSwitchEnabled(state)} aria-label={`Send needs you to ${label}`} onChange={(e) => void run({ enabled: e.target.checked })} />
      </div>
      {open && row && (
        <div className="cp-ch-body">
          {state === 'disconnected' && <StatusPanel variant="warn" headline={`${label}'s worker is disconnected`} detail="Nothing is sent until it's back." />}
          <section className="cp-ch-sec">
            <h4 className="cp-ch-h4">Sends to</h4>
            <div className="cp-ui-hrow">
              <span>{sendsTo(row)}</span>
              {row.paired && (
                <Button size="sm" variant="ghost" onClick={() => void change()}>
                  Change
                </Button>
              )}
            </div>
            <p className="cp-ui-desc">{id === 'email' ? emailOnlyLine() : onlyOwnerLine(label)}</p>
          </section>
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
            <label className="cp-ch-level">
              <Switch checked={row.level === 'answer'} aria-label={LEVEL_SWITCH} onChange={(e) => void run(levelChange(e.target.checked))} />
              <span className="cp-ch-text">
                <strong>{LEVEL_SWITCH}</strong>
                <span className="cp-ui-meta">{id === 'email' ? 'Off: a question arrives as a notice, and you answer on this machine.' : 'Off: a question arrives as a notice, without its choices or buttons.'}</span>
              </span>
            </label>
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
            <Button size="sm" variant="secondary" disabled={testing === 'busy' || state === 'disconnected' || !row.paired} onClick={() => void test()}>
              {testing === 'busy' ? 'Sending…' : 'Send a test'}
            </Button>
            <span className="cp-ui-meta" role="status">
              {testing === 'sent' ? 'Test sent.' : (lastSentLine(row, Date.now()) ?? 'Nothing sent yet')}
            </span>
          </div>
          {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={`${error} Nothing was sent.`} />}
        </div>
      )}
      {!open && error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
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
                  <span className="cp-ui-meta">{ZONE[id].to}</span>
                  <span className="cp-ui-meta">{ZONE[id].how}</span>
                </li>
              ))}
            </ul>
            <div className="cp-sh-never">
              <span className="cp-ui-meta">Never leaves for any channel</span>
              <Chips kind="Never leaves" items={leavesFor('', 'notify').never.map((label) => ({ label, lock: true }))} />
              <span className="cp-ui-meta">iii cloud never sees any of this: each channel's worker sends it from this machine.</span>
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

export function ChannelsPanel({ host }: { host: Host }) {
  const read = useCallback(() => fetchChannels(host.iii), [host])
  const live = useRead(host, 'channels', read, LIVE_EVENTS)
  const [open, setOpen] = useState<ChannelId | null>(null)
  const [linking, setLinking] = useState<ChannelId | null>(null)
  const [leaves, setLeaves] = useState(false)
  const refresh = useRef(live.refresh)
  refresh.current = live.refresh
  const changed = useCallback(() => refresh.current(), [])
  const rows = live.data ?? []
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
      {live.error && !live.data && <StatusPanel variant="alert" role="alert" headline="Couldn't read the channels" detail={`${live.error} Your work keeps running.`} action={<Retry onClick={live.refresh} />} />}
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
      {leaves && <BoundaryDialog rows={rows} onClose={() => setLeaves(false)} />}
    </section>
  )
}

// --- Chat from iii cloud --------------------------------------------------------------------------

/** "Review…" of a new browser's key: the person compares it with the one the browser shows. */
export function ReviewKeyDialog({ fingerprint, label, onBlock, onClose }: { fingerprint: string | null | undefined; label?: string; onBlock: () => void | Promise<void>; onClose: () => void }) {
  const [busy, setBusy] = useState(false)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>Check the key</DialogTitle>
        <DialogDescription>{`${label ?? 'A new browser'} can chat with this machine from iii cloud.`}</DialogDescription>
        <code className="cp-ch-print" aria-label="Key fingerprint">
          {fingerprintText(fingerprint) || '—'}
        </code>
        <p className="cp-ui-desc">It must match the key that browser shows under Chat › End-to-end. If it doesn't, block it.</p>
        <div className="cp-sh-actions">
          <Button variant="ghost" onClick={onClose}>
            Keep it
          </Button>
          <Button
            variant="destructive"
            disabled={busy}
            onClick={async () => {
              setBusy(true)
              try {
                await onBlock()
              } finally {
                setBusy(false)
                onClose()
              }
            }}
          >
            Block
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

export function ChatFromCloudPanel({ federation: f, apply }: { host?: Host; federation: Federation; apply: Apply }) {
  const { confirm, dialog } = useConfirm()
  const [error, setError] = useState<string | null>(null)
  const state = chatPanelState(f)
  const keys = f.chat_keys ?? []
  const live = activeKeys(keys)
  const blocked = keys.filter((k) => k.blocked_at)
  const now = Date.now()
  const run = async (change: FederationChange) => setError(await apply(change))
  const revoke = async (id: string, name: string) => {
    const agreed = await confirm({
      title: `Block ${name}?`,
      description: 'It can no longer read or send chat messages here. It needs a new key to chat again.',
      confirmLabel: 'Revoke',
      tone: 'danger',
    })
    if (agreed) await run({ chat_key: { id, blocked: true } })
  }
  return (
    <section className="cp-ch" aria-label="Chat from iii cloud">
      <header className="cp-ch-top">
        <div>
          <h3 className="cp-sh-h3">Chat from iii cloud</h3>
          <p className="cp-ui-meta">Browsers that can talk to this machine's agents</p>
        </div>
        <Switch checked={state === 'on'} disabled={state === 'blocked_by_accept'} aria-label="Chat from iii cloud" onChange={(e) => void run({ chat: e.target.checked })} />
      </header>
      {state === 'blocked_by_accept' && <p className="cp-ui-desc">Needs Accept work on, with Agent sessions.</p>}
      {live.length === 0 && blocked.length === 0 && state !== 'blocked_by_accept' && (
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
              {k.blocked_at ? (
                <Badge variant="default">Blocked</Badge>
              ) : (
                <Button size="sm" variant="secondary" onClick={() => void revoke(k.id, k.label)}>
                  <KeyRound size={16} />
                  Revoke
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      <p className="cp-ui-desc">{CHAT_FOOT}</p>
      {error && <StatusPanel variant="alert" role="alert" headline="Couldn't change that" detail={error} />}
      {dialog}
    </section>
  )
}

