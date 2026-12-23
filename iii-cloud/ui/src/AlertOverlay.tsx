// What iii cloud says while the person works elsewhere: a failed deploy, one waiting for them, an engine restarting
// or down, a worker that keeps restarting. Drawn over any console screen (an `OverlayRegistration`), from the worker's book of alerts: read once
// (`iii-cloud::alerts`), then pushed (`iii-cloud::on-change`, kind `alerts`). Nothing here reads on a timer.
// Desktop: a stack of up to 3 at the top right. A phone (under 640px): one white band at the top, the most important.

import type { Host } from '@iii-dev/console-ui'
import { Button, DropdownMenuItem, IconButton, Kbd } from '@iii-dev/console-ui'
import { Bot, X } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import { ago, PAGE_ID } from './model'
import { Dot, Spinner, useNow } from './parts'
import type { Route } from './route'
import type { Alerts, CloudAlert, Status } from './types'

const HANDLER = 'iii::iii-cloud-ui::alerts'
const PHONE = '(max-width: 639px)'

/** What fails now (a failure, a down engine, a crash loop whose calls fail) is red; waiting for the person, or an engine coming back, is amber. */
const failing = (a: CloudAlert) => a.kind === 'failed' || a.kind === 'engine_down' || a.kind === 'crashloop'
const tone = (a: CloudAlert) => (failing(a) ? 'alert' : 'warn')
/** The most important first (a failure, a dead engine or a crash loop, then a wait for the person, then a restart): on every screen size. */
const rank = (a: CloudAlert) => (failing(a) ? 0 : a.kind === 'needs_action' ? 1 : 2)
/** A wait for the person's approval is never dropped by a click that did not read it. */
const waits = (a: CloudAlert) => a.kind === 'needs_action'
const action = (a: CloudAlert) => (a.kind === 'needs_action' ? 'Review' : 'Open')

/** Where the alert's action goes: the deployment's screen to approve it, its record when it failed, else the environment. */
export function routeOf(a: CloudAlert): Route {
  if (a.kind === 'needs_action' && a.deployment)
    return { at: 'deploy', env: a.environment_id, deploy: a.deployment.id, review: true }
  if (a.kind === 'failed' && a.deployment) return { at: 'env', env: a.environment_id, deploy: a.deployment.id }
  return { at: 'env', env: a.environment_id }
}

/**
 * Takes up the project an environment is of, when it is another one (`project::use`), as the page does for its own
 * switch. False when that failed: the page opens anyway, and says what it cannot show.
 */
export async function takeUp(host: Host, environment: string, project?: string | null): Promise<boolean> {
  try {
    const s = await host.iii.call<Status>('iii-cloud::status', {})
    const here = s.project?.environments.some((e) => e.id === environment) || s.project?.environment?.id === environment
    const recent = here ? undefined : s.recent_projects?.find((r) => r.cloud_project_id === project)
    if (recent)
      await host.iii.call('iii-cloud::project::use', {
        path: recent.path,
        cloud_project_id: recent.cloud_project_id,
        environment_id: environment,
        mode: recent.mode,
      })
    return true
  } catch {
    return false
  }
}

const subscribePhone = (l: () => void) => {
  if (typeof window.matchMedia !== 'function') return () => undefined
  const q = window.matchMedia(PHONE)
  q.addEventListener('change', l)
  return () => q.removeEventListener('change', l)
}
export const usePhone = () => useSyncExternalStore(subscribePhone, onPhone, () => false)
const onPhone = () => typeof window.matchMedia === 'function' && window.matchMedia(PHONE).matches

/**
 * The book, as the worker holds it: the first read, then every push (a push wins over a read that came later).
 * `as` names another listener, for a second reader of the same book (the header's bell).
 */
export function useAlerts(host: Host, as = ''): CloudAlert[] {
  const [alerts, setAlerts] = useState<CloudAlert[]>([])
  const handler = as ? `${HANDLER}::${as}` : HANDLER
  useEffect(() => {
    let pushed = false
    const off = host.iii.on<{ record?: Alerts }>(handler, (ev) => {
      if (!ev?.record || !Array.isArray(ev.record.alerts)) return
      pushed = true
      setAlerts(ev.record.alerts)
    })
    const unobserve = host.iii.observe(
      { function_id: 'iii-cloud::on-change', filters: { 'input.kind': { $eq: 'alerts' } } },
      `${handler}::${host.iii.browserId}`,
    )
    host.iii
      .call<Alerts>('iii-cloud::alerts', {})
      .then((r) => {
        if (!pushed && Array.isArray(r?.alerts)) setAlerts(r.alerts)
      })
      .catch(() => undefined)
    return () => {
      unobserve()
      off()
    }
  }, [host, handler])
  return alerts
}

/** Opening an alert and dismissing it: shared by the overlay's cards and the header's bell. */
export function useAlertActions(host: Host) {
  // The alerts being opened (their button is off, with a spinner), and one line when a dismiss did not go through.
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set())
  const [failed, setFailed] = useState(false)
  const dismiss = useCallback(
    async (body: { id: string } | { all: true }) => {
      try {
        await host.iii.call('iii-cloud::alerts::dismiss', body)
        setFailed(false)
        return true
      } catch {
        setFailed(true)
        return false
      }
    },
    [host],
  )
  // Open the page where the alert is, and dismiss it once that worked: the person has seen it (an approval stays
  // until it is decided). When its project can't be taken up the page opens anyway and the alert stays.
  const open = useCallback(
    async (a: CloudAlert) => {
      setBusy((b) => new Set(b).add(a.id))
      const switched = await takeUp(host, a.environment_id, a.cloud_project_id)
      host.panels?.open({ pageId: PAGE_ID, context: routeOf(a) as never })
      if (switched && !waits(a)) await dismiss({ id: a.id })
      setBusy((b) => {
        const next = new Set(b)
        next.delete(a.id)
        return next
      })
    },
    [host, dismiss],
  )
  return { busy, failed, open, dismiss }
}

/** The alerts as menu rows, the most important first: what the header's bell lists. Choosing one opens its place. */
export function AlertRows({ host, alerts }: { host: Host; alerts: CloudAlert[] }) {
  const { open, busy } = useAlertActions(host)
  return [...alerts]
    .sort((x, y) => rank(x) - rank(y))
    .map((a) => (
      <DropdownMenuItem key={a.id} className="cl-bell-row" disabled={busy.has(a.id)} onSelect={() => void open(a)}>
        <Dot tone={tone(a)} />
        <span className="cl-bell-text">
          <strong>{a.title}</strong>
          <span>{`${a.project} · ${a.environment} · ${ago(a.at).replace('just now', 'now')}`}</span>
        </span>
        <span className="cl-bell-act">{action(a)}</span>
      </DropdownMenuItem>
    ))
}

/** `first`: what is drawn above them, in the same place (`ProductionCards`). */
export function AlertOverlay({ host, first = null }: { host: Host; first?: ReactNode }) {
  const alerts = useAlerts(host)
  const phone = usePhone()
  const [expanded, setExpanded] = useState(false)
  // The ages tick: "3 min ago" is not read once and left.
  useNow(60_000)
  const { open, busy, failed, dismiss } = useAlertActions(host)
  const ranked = [...alerts].sort((x, y) => rank(x) - rank(y))
  const top = ranked[0]
  // Esc dismisses the card on top (never an approval), when nothing else is taking the key: focus on the page's
  // body or inside the card, no dialog open.
  useEffect(() => {
    if (phone || !top || waits(top)) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return
      const t = e.target as HTMLElement | null
      if (t && t !== document.body && !t.closest('.iii-cloud-alerts')) return
      if (document.querySelector('[role="dialog"], [role="menu"]')) return
      void dismiss({ id: top.id })
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [phone, top, dismiss])
  if (alerts.length === 0 && !first) return null
  const open1 = (a: CloudAlert, size: 'sm' | 'lg') => (
    <Button
      size={size}
      variant="secondary"
      className={size === 'sm' ? 'cl-xs' : undefined}
      disabled={busy.has(a.id)}
      onClick={() => void open(a)}
    >
      {busy.has(a.id) ? <Spinner /> : null}
      {action(a)}
    </Button>
  )
  const lost = failed ? (
    <p className="iii-cloud-alert-meta" role="alert">
      Couldn't dismiss that. Try again.
    </p>
  ) : null
  const note = (a: CloudAlert) => `${a.project} · ${a.environment} · ${ago(a.at).replace('just now', 'now')}`

  if (phone) {
    // "N more" opens the rest.
    const list = expanded ? ranked : ranked.slice(0, 1)
    return (
      <section className="iii-cloud-alerts" data-iii-ui="iii-cloud" data-phone="" aria-label="From iii cloud">
        {first}
        {list.map((a, i) => (
          <div className="iii-cloud-alert" key={a.id} role="status">
            <Dot tone={tone(a)} />
            <div className="iii-cloud-alert-body">
              <strong className="iii-cloud-alert-title">{a.title}</strong>
              <span className="iii-cloud-alert-meta">{note(a)}</span>
              <span className="iii-cloud-alert-detail">{a.detail}</span>
              <div className="iii-cloud-alert-actions">
                {open1(a, 'lg')}
                {i === 0 && alerts.length > 1 ? (
                  <Button size="lg" variant="ghost" onClick={() => setExpanded(!expanded)}>
                    {expanded ? 'Show less' : `${alerts.length - 1} more`}
                  </Button>
                ) : null}
              </div>
            </div>
            <IconButton label="Dismiss" variant="ghost" onClick={() => void dismiss({ id: a.id })}>
              <X />
            </IconButton>
          </div>
        ))}
        {lost}
      </section>
    )
  }
  if (alerts.length === 0)
    return (
      <section className="iii-cloud-alerts" data-iii-ui="iii-cloud" aria-label="From iii cloud">
        {first}
      </section>
    )
  // One card, the most important alert; "N more" opens the rest in the same card.
  const list = expanded ? ranked : [top]
  const ask = (a: CloudAlert) => {
    host.chat?.compose?.({
      text: `${a.title} (${a.project} · ${a.environment}). ${a.detail} Look into it and tell me what you find.`,
    })
  }
  return (
    <section className="iii-cloud-alerts" data-iii-ui="iii-cloud" aria-label="From iii cloud">
      {first}
      <div className="iii-cloud-alertcard">
        {list.map((a) => (
          <div className="iii-cloud-alert" key={a.id} role="status">
            <Dot tone={tone(a)} />
            <div className="iii-cloud-alert-body">
              <span className="iii-cloud-alert-meta">{note(a)}</span>
              <strong className="iii-cloud-alert-title">{a.title}</strong>
              <span className="iii-cloud-alert-detail">{a.detail}</span>
              <div className="iii-cloud-alert-actions">
                {open1(a, 'sm')}
                {host.chat?.compose ? (
                  <Button size="sm" variant="ghost" className="cl-xs" onClick={() => ask(a)}>
                    <Bot aria-hidden />
                    Ask your agent
                  </Button>
                ) : null}
              </div>
            </div>
            <IconButton label="Dismiss" variant="ghost" onClick={() => void dismiss({ id: a.id })}>
              <X />
            </IconButton>
          </div>
        ))}
        <div className="iii-cloud-alerts-foot">
          {alerts.length > 1 ? (
            <button type="button" className="iii-cloud-alerts-more" onClick={() => setExpanded(!expanded)}>
              {expanded ? 'Show less' : `${alerts.length - 1} more`}
            </button>
          ) : null}
          {alerts.length > 1 && !waits(top) ? <span aria-hidden>·</span> : null}
          {waits(top) ? null : (
            <span className="iii-cloud-alerts-esc">
              <Kbd>Esc</Kbd> dismiss
            </span>
          )}
        </div>
      </div>
      {lost}
    </section>
  )
}
