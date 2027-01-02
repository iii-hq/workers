// An agent that may act on production is never silent: a card over any console screen, at once, with who allowed it as
// far as the worker knows, and Stop. It stays when that is over, until the person puts it away: whoever was away reads
// that it happened (`status.production`, then `iii-cloud::on-change` of kind `production`).

import type { Host } from '@iii-dev/console-ui'
import { Button, IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { AlertOverlay, takeUp, usePhone } from './AlertOverlay'
import { Dot, Spinner, useNow } from './cardParts'
import { ago, PAGE_ID } from './model'
import type { InProduction, Production, ScreenKind, Status } from './types'

const HANDLER = 'iii::iii-cloud-ui::production'
/** What this browser put away: one entry for each time it was given. */
const SEEN = 'iii-cloud:seen-production'
/** The ones that are over are two at most; one that may act now is never left out. */
const OVER_MAX = 2

const PLACE: Record<ScreenKind, string> = {
  web: 'the web page',
  android: 'the iii app on Android',
  apple: 'the iii app on iPhone or iPad',
  computer: 'the iii app on a computer',
}

const once = (p: InProduction) => `${p.handoff_id}@${p.given.at}`

function seen(): string[] {
  try {
    const all: unknown = JSON.parse(localStorage.getItem(SEEN) ?? '[]')
    return Array.isArray(all) ? all.filter((x) => typeof x === 'string') : []
  } catch {
    return []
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

function Card({ host, p, phone, onSeen }: { host: Host; p: InProduction; phone: boolean; onSeen: () => void }) {
  const [busy, setBusy] = useState<'stop' | 'open' | null>(null)
  const [failed, setFailed] = useState(false)
  const size = phone ? 'lg' : 'sm'
  const small = phone ? undefined : 'cl-xs'
  const stop = async () => {
    setBusy('stop')
    setFailed(false)
    try {
      await host.iii.call('iii-cloud::handoff::stop', { id: p.handoff_id })
    } catch {
      setFailed(true)
    }
    setBusy(null)
  }
  const open = async () => {
    setBusy('open')
    await takeUp(host, p.environment_id, p.cloud_project_id)
    host.panels?.open({ pageId: PAGE_ID, context: { at: 'env', env: p.environment_id } as never })
    setBusy(null)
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
            <Button
              size={size}
              variant="destructive"
              className={small}
              disabled={busy !== null}
              onClick={() => void stop()}
            >
              {busy === 'stop' ? <Spinner /> : null}
              Stop
            </Button>
          ) : null}
          <Button
            size={size}
            variant="secondary"
            className={small}
            disabled={busy !== null}
            onClick={() => void open()}
          >
            {busy === 'open' ? <Spinner /> : null}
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

/** The page's overlay: who may act on production first, then what iii cloud says (`AlertOverlay`). */
export function CloudOverlay({ host }: { host: Host }) {
  const all = useProduction(host)
  const [away, setAway] = useState(seen)
  const phone = usePhone()
  useNow(60_000)
  const putAway = (p: InProduction) => {
    const next = [once(p), ...seen()].slice(0, 50)
    try {
      localStorage.setItem(SEEN, JSON.stringify(next))
    } catch {
      // It is put away in this page alone.
    }
    setAway((now) => [...now, once(p)])
  }
  const left = all.filter((p) => !away.includes(once(p)))
  const shown = [...left.filter((p) => p.now), ...left.filter((p) => !p.now).slice(0, OVER_MAX)]
  const cards = shown.map((p) => <Card key={once(p)} host={host} p={p} phone={phone} onSeen={() => putAway(p)} />)
  const first =
    shown.length === 0 ? null : phone ? cards : <div className="iii-cloud-alertcard iii-cloud-production">{cards}</div>
  return <AlertOverlay host={host} first={first} />
}
