// What iii cloud says while the person works elsewhere: a failed deploy, one waiting for them, an engine restarting
// or down, a worker that keeps restarting. Drawn over any console screen (an `OverlayRegistration`), from the worker's book of alerts: read once
// (`iii-cloud::alerts`), then pushed (`iii-cloud::on-change`, kind `alerts`). Nothing here reads on a timer.
// Desktop: a card at the top right. A phone (under 640px): one line above the pane, which the console makes room for, so it
// covers nothing; it says the most important, how many more there are, and opens them all. Both show news once and fold by
// themselves into a tab in the screen's side gutter, where no pane has content: an outage can last an hour, and the person
// works meanwhile.

import type { Host } from '@iii-dev/console-ui'
import { Button, DropdownMenuItem, IconButton, Kbd } from '@iii-dev/console-ui'
import { Bot, ChevronDown, X } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { hubOf } from './hub'
import { ago, PAGE_ID, plural } from './model'
import { Dot, Spinner, useNow } from './parts'
import type { Route } from './route'
import type { Alerts, CloudAlert, Status } from './types'

const HANDLER = 'iii::iii-cloud-ui::alerts'
const PHONE = '(max-width: 639px)'
/** How long news stays over the screen before it folds: enough to read its three lines and reach for a button. */
const NEWS_MS = 10_000
/** The alerts this browser showed already: a reload never puts an old outage over the screen again. */
const SHOWN = 'iii-cloud:alerts:shown'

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
    if (recent) {
      await host.iii.call('iii-cloud::project::use', {
        path: recent.path,
        cloud_project_id: recent.cloud_project_id,
        environment_id: environment,
        mode: recent.mode,
      })
      hubOf(host).used(environment)
      void hubOf(host).refresh(false)
    }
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

/** Which alerts were shown, by id. Best effort: without storage, a reload shows them once more. */
function readShown(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(SHOWN) ?? '[]')
    return Array.isArray(ids) ? ids.filter((id) => typeof id === 'string') : []
  } catch {
    return []
  }
}

/**
 * Whether the card is over the screen. News (an alert this browser has not shown) puts it there for `NEWS_MS`, longer
 * while the person is on it; then it folds. Unfolded by the person, it stays until they fold it.
 */
function useFold(alerts: CloudAlert[]) {
  const [over, setOver] = useState<'news' | 'person' | null>(null)
  const [held, setHeld] = useState(false)
  const [news, setNews] = useState<readonly string[]>([])
  const shown = useRef<string[] | null>(null)
  const fold = useCallback(() => {
    setHeld(false)
    setNews([])
    setOver(null)
  }, [])
  const ids = alerts.map((a) => a.id).join('\n')
  useEffect(() => {
    if (!ids) return fold()
    shown.current ??= readShown()
    const now = ids.split('\n')
    const known = shown.current
    const fresh = now.filter((id) => !known.includes(id))
    if (!fresh.length) return
    shown.current = now
    setNews(fresh)
    try {
      localStorage.setItem(SHOWN, JSON.stringify(now))
    } catch {
      // Kept for this tab.
    }
    setOver((o) => o ?? 'news')
  }, [ids, fold])
  useEffect(() => {
    if (over !== 'news' || held) return
    const t = setTimeout(fold, NEWS_MS)
    return () => clearTimeout(t)
  }, [over, held, ids, fold])
  return {
    over: over !== null,
    /** The person brought it up. */
    open: over === 'person',
    /** What the card came up for: it leads, before an outage the person knows of. */
    news,
    unfold: useCallback(() => setOver('person'), []),
    fold,
    hold: {
      onPointerEnter: () => setHeld(true),
      onPointerLeave: () => setHeld(false),
      onFocus: () => setHeld(true),
      onBlur: () => setHeld(false),
    },
  }
}

/** What is drawn above the alerts, in the same place (`ProductionCards`), and what a phone's line says of it. */
export type Lead = {
  /** `opened`: a card took the person to a page. */
  cards: (opened: () => void) => ReactNode
  count: number
  words: string
  /** One of them may act now. */
  now: boolean
  /** The one button of a phone's line. */
  act?: ReactNode
}

export function AlertOverlay({ host, lead = null }: { host: Host; lead?: Lead | null }) {
  const alerts = useAlerts(host)
  const { over, open: byPerson, news, unfold, fold, hold } = useFold(alerts)
  const phone = usePhone()
  // On a phone the list is over the page it leads to.
  const first = lead?.cards(phone ? fold : () => undefined)
  // Hide hands the focus to the tab, and the tab hands it to the card.
  const byHand = useRef(false)
  const take = useCallback((n: HTMLElement | null) => {
    if (!n || !byHand.current) return
    byHand.current = false
    n.focus({ preventScroll: true })
  }, [])
  const [expanded, setExpanded] = useState(false)
  // The ages tick: "3 min ago" is not read once and left.
  useNow(60_000)
  const { open, busy, failed, dismiss } = useAlertActions(host)
  const old = (a: CloudAlert) => (over && news.includes(a.id) ? 0 : 1)
  const ranked = [...alerts].sort((x, y) => old(x) - old(y) || rank(x) - rank(y))
  const top = ranked[0]
  // Esc dismisses the card on top (never an approval), when nothing else is taking the key: focus on the page's
  // body or inside the card, no dialog open.
  useEffect(() => {
    if (!over || phone || !top || waits(top)) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return
      const t = e.target as HTMLElement | null
      if (t && t !== document.body && !t.closest('.iii-cloud-alerts')) return
      if (document.querySelector('[role="dialog"], [role="menu"]')) return
      void dismiss({ id: top.id })
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [over, phone, top, dismiss])
  const show = () => {
    byHand.current = true
    unfold()
  }
  const hide = () => {
    byHand.current = true
    fold()
  }
  // Who may act on production is never folded: Stop stays in reach, beside the tab of the rest.
  const alone =
    first && !phone ? (
      <section className="iii-cloud-alerts" data-iii-ui="iii-cloud" aria-label="From iii cloud">
        {first}
      </section>
    ) : null
  const total = (lead?.count ?? 0) + alerts.length
  if (total === 0) return null
  if (alerts.length === 0 && !phone) return alone
  if (phone && !byPerson && (lead || over))
    return (
      <section
        className="iii-cloud-alerts"
        data-iii-ui="iii-cloud"
        data-phone=""
        data-overlay-strip
        aria-label="From iii cloud"
      >
        <div className="iii-cloud-alertline" role="status">
          <button ref={take} type="button" aria-expanded={false} onClick={show}>
            <Dot tone={lead ? (lead.now ? 'alert' : 'warn') : tone(top)} />
            <span>{lead?.words ?? top.title}</span>
            {total > 1 ? <b>+{total - 1}</b> : null}
            <ChevronDown aria-hidden />
          </button>
          {lead?.act}
        </div>
      </section>
    )
  if (!over && !(phone && byPerson)) {
    const words = alerts.length === 1 ? top.title : `${plural(alerts.length, 'alert')} from iii cloud`
    return (
      <>
        {alone}
        <button
          ref={take}
          type="button"
          className="iii-cloud-alerttab"
          data-iii-ui="iii-cloud"
          data-phone={phone ? '' : undefined}
          aria-label={`Show ${words}`}
          title={words}
          onClick={show}
        >
          <Dot tone={tone(top)} />
        </button>
      </>
    )
  }
  // What waits for the person stays in the book after it was opened: its card would sit over the page it opened.
  const go = (a: CloudAlert) => void open(a).then(() => (phone || waits(a)) && fold())
  const open1 = (a: CloudAlert, size: 'sm' | 'lg') => (
    <Button
      size={size}
      variant="secondary"
      className={size === 'sm' ? 'cl-xs' : undefined}
      disabled={busy.has(a.id)}
      onClick={() => go(a)}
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

  if (phone)
    return (
      <section
        ref={take}
        tabIndex={-1}
        className="iii-cloud-alerts"
        data-iii-ui="iii-cloud"
        data-phone=""
        data-overlay-strip
        aria-label="From iii cloud"
        {...hold}
      >
        {first}
        {ranked.map((a) => (
          <div className="iii-cloud-alert" key={a.id} role="status">
            <Dot tone={tone(a)} />
            <div className="iii-cloud-alert-body">
              <strong className="iii-cloud-alert-title">{a.title}</strong>
              <span className="iii-cloud-alert-meta">{note(a)}</span>
              <span className="iii-cloud-alert-detail">{a.detail}</span>
              <div className="iii-cloud-alert-actions">{open1(a, 'lg')}</div>
            </div>
            <IconButton label="Dismiss" variant="ghost" onClick={() => void dismiss({ id: a.id })}>
              <X />
            </IconButton>
          </div>
        ))}
        {lost}
        <Button size="lg" variant="ghost" className="iii-cloud-alerts-rest" onClick={hide}>
          Hide
        </Button>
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
    <section
      ref={take}
      tabIndex={-1}
      className="iii-cloud-alerts"
      data-iii-ui="iii-cloud"
      aria-label="From iii cloud"
      {...hold}
    >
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
          <button type="button" className="iii-cloud-alerts-more iii-cloud-alerts-hide" onClick={hide}>
            Hide
          </button>
        </div>
      </div>
      {lost}
    </section>
  )
}
