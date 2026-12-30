// An agent that may act on production is never silent: a card over any console screen, at once, with who allowed it as
// far as the worker knows, and Stop. It stays when that is over, until the person puts it away, in the browser that said
// it could: in another one it is news of nothing (`status.production`, then `iii-cloud::on-change` of kind `production`).

import type { Host } from '@iii-dev/console-ui'
import { Button, IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { AlertOverlay, type Lead, takeUp, usePhone } from './AlertOverlay'
import { ago, PAGE_ID } from './model'
import { Dot, Spinner, useNow } from './parts'
import type { InProduction, Production, ScreenKind, Status } from './types'

const HANDLER = 'iii::iii-cloud-ui::production'
/** What this browser put away: one entry for each time it was given. */
const SEEN = 'iii-cloud:seen-production'
/** What this browser showed while the agent could act. */
const SAID = 'iii-cloud:said-production'
/** The ones that are over are two at most; one that may act now is never left out. */
const OVER_MAX = 2

const PLACE: Record<ScreenKind, string> = {
  web: 'the web page',
  android: 'the iii app on Android',
  apple: 'the iii app on iPhone or iPad',
  computer: 'the iii app on a computer',
}

const once = (p: InProduction) => `${p.handoff_id}@${p.given.at}`

function kept(key: string): string[] {
  try {
    const all: unknown = JSON.parse(localStorage.getItem(key) ?? '[]')
    return Array.isArray(all) ? all.filter((x) => typeof x === 'string') : []
  } catch {
    return []
  }
}
function keep(key: string, more: string[]) {
  try {
    localStorage.setItem(key, JSON.stringify([...new Set([...more, ...kept(key)])].slice(0, 50)))
  } catch {
    // It is kept in this page alone.
  }
}

/** Who allowed it, as far as the worker knows. */
export function allowedFrom(p: InProduction): string {
  const place = p.given.screen
    ? `Allowed from ${PLACE[p.given.screen]}.`
    : 'Nobody knows which screen it was allowed from.'
  if (p.given.known_device === false) return `${place} The agent was started on another device.`
  if (p.given.known_device) return place
  return p.given.new_connection ? `${place} That screen connected after the agent started.` : place
}

/** Every one of them: read once, then pushed, and read again when the page is looked at again. A push wins over a read. */
function useProduction(host: Host): InProduction[] {
  const [all, setAll] = useState<InProduction[]>([])
  useEffect(() => {
    let pushes = 0
    let rev = 0
    const read = () => {
      const before = pushes
      host.iii
        .call<Status>('iii-cloud::status', {})
        .then((s) => {
          if (before === pushes && Array.isArray(s?.production)) setAll(s.production)
        })
        .catch(() => undefined)
    }
    const off = host.iii.on<{ record?: Production; rev?: number }>(HANDLER, (ev) => {
      if (!Array.isArray(ev?.record?.handoffs) || (ev.rev ?? rev) < rev) return
      rev = ev.rev ?? rev
      pushes += 1
      setAll(ev.record.handoffs)
    })
    const unobserve = host.iii.observe(
      { function_id: 'iii-cloud::on-change', filters: { 'input.kind': { $eq: 'production' } } },
      `${HANDLER}::${host.iii.browserId}`,
    )
    read()
    const again = () => {
      if (document.visibilityState === 'visible') read()
    }
    document.addEventListener('visibilitychange', again)
    return () => {
      document.removeEventListener('visibilitychange', again)
      unobserve()
      off()
    }
  }, [host])
  return all
}

function useStop(host: Host, p: InProduction) {
  const [stopping, setStopping] = useState(false)
  const [failed, setFailed] = useState(false)
  const stop = async () => {
    setStopping(true)
    setFailed(false)
    try {
      await host.iii.call('iii-cloud::handoff::stop', { id: p.handoff_id })
    } catch {
      setFailed(true)
    }
    setStopping(false)
  }
  return { stopping, failed, stop }
}

/** Stop in a phone's line: one press, without opening it. */
function LineStop({ host, p }: { host: Host; p: InProduction }) {
  const { stopping, failed, stop } = useStop(host, p)
  return (
    <Button size="lg" variant="destructive" disabled={stopping} onClick={() => void stop()}>
      {stopping ? <Spinner /> : null}
      {failed ? "Didn't stop. Try again" : 'Stop'}
    </Button>
  )
}

type CardProps = { host: Host; p: InProduction; phone: boolean; onSeen: () => void; onOpened: () => void }
function Card({ host, p, phone, onSeen, onOpened }: CardProps) {
  const [opening, setOpening] = useState(false)
  const { stopping, failed, stop } = useStop(host, p)
  const busy = opening || stopping
  const size = phone ? 'lg' : 'sm'
  const small = phone ? undefined : 'cl-xs'
  const open = async () => {
    setOpening(true)
    await takeUp(host, p.environment_id, p.cloud_project_id)
    host.panels?.open({ pageId: PAGE_ID, context: { at: 'env', env: p.environment_id } as never })
    setOpening(false)
    onOpened()
  }
  const place = [p.project, p.environment, ago(p.given.at).replace('just now', 'now')].filter(Boolean).join(' · ')
  return (
    <div className="iii-cloud-alert" role="status">
      <Dot tone={p.now ? 'alert' : 'warn'} />
      <div className="iii-cloud-alert-body">
        <span className="iii-cloud-alert-meta">{place}</span>
        <strong className="iii-cloud-alert-title">
          {p.now ? 'An agent may act on production' : 'An agent could act on production'}
        </strong>
        {p.name ? <span className="iii-cloud-alert-name">{p.name}</span> : null}
        {p.title ? <span className="iii-cloud-alert-detail">{p.title}</span> : null}
        <span className="iii-cloud-alert-detail">
          {allowedFrom(p)} {p.now ? "If that wasn't you, stop it." : 'The agent no longer can.'}
        </span>
        {failed ? (
          <span className="iii-cloud-alert-detail" role="alert">
            The agent did not stop. Try again.
          </span>
        ) : null}
        <div className="iii-cloud-alert-actions">
          {p.now ? (
            <Button size={size} variant="destructive" className={small} disabled={busy} onClick={() => void stop()}>
              {stopping ? <Spinner /> : null}
              Stop
            </Button>
          ) : null}
          <Button size={size} variant="secondary" className={small} disabled={busy} onClick={() => void open()}>
            {opening ? <Spinner /> : null}
            Open
          </Button>
        </div>
      </div>
      <IconButton label="Dismiss" variant="ghost" onClick={onSeen}>
        <X />
      </IconButton>
    </div>
  )
}

const words = (n: number, now: boolean) =>
  `${n === 1 ? 'An agent' : `${n} agents`} ${now ? 'may' : 'could'} act on production`

/** The page's overlay: who may act on production first, then what iii cloud says (`AlertOverlay`). */
export function CloudOverlay({ host }: { host: Host }) {
  const all = useProduction(host)
  const [away, setAway] = useState(() => kept(SEEN))
  const [said, setSaid] = useState(() => kept(SAID))
  const phone = usePhone()
  useNow(60_000)
  // It could act while this browser was there to say so: here, that it no longer can is news.
  const may = all
    .filter((p) => p.now)
    .map(once)
    .join('\n')
  useEffect(() => {
    if (!may) return
    const now = may.split('\n')
    keep(SAID, now)
    setSaid((had) => [...new Set([...had, ...now])])
  }, [may])
  const putAway = (p: InProduction) => {
    keep(SEEN, [once(p)])
    setAway((now) => [...now, once(p)])
  }
  const left = all.filter((p) => !away.includes(once(p)))
  const now = left.filter((p) => p.now)
  const shown = [...now, ...left.filter((p) => !p.now && said.includes(once(p))).slice(0, OVER_MAX)]
  const cards = (opened: () => void) =>
    shown.map((p) => <Card key={once(p)} host={host} p={p} phone={phone} onSeen={() => putAway(p)} onOpened={opened} />)
  const lead: Lead | null = shown.length
    ? {
        cards: (opened) =>
          phone ? cards(opened) : <div className="iii-cloud-alertcard iii-cloud-production">{cards(opened)}</div>,
        count: shown.length,
        words: words(now.length || shown.length, now.length > 0),
        now: now.length > 0,
        // Of several, each has its own in the list the line opens.
        act: now.length === 1 ? <LineStop key={once(now[0])} host={host} p={now[0]} /> : null,
      }
    : null
  return <AlertOverlay host={host} lead={lead} />
}
