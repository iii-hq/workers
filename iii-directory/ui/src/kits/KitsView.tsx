/**
 * The Kits section of the Directory page, on the same frame as Agents and
 * Skills: the library column lists plans waiting for review, then installed
 * kits; the document shows one installed kit (screen B), a plan under
 * review (C install, D update, F removal), or — with nothing open — what
 * kits are and the one way in, "Install kit". Everything refreshes on
 * `directory::kits::on-change`.
 */

import {
  Button,
  type Host,
  PageSidebar,
  ShadcnButton,
  ShadcnDropdownMenu,
  ShadcnDropdownMenuContent,
  ShadcnDropdownMenuGroup,
  ShadcnDropdownMenuItem,
  ShadcnDropdownMenuTrigger,
  Skeleton,
  StatusPanel,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  useConfirm,
} from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { useContainerNarrow, usePaneState, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { ArrowUpCircle, Clock, Ellipsis, Plus, Puzzle, RefreshCw, Trash2 } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { ago } from '../lib/format'
import { type BrowserRow, CopyGlyph } from '../page/browser'
import { Library } from '../page/library'
import { countLabel } from '../page/library-model'
import { errorText, KITS_ON_CHANGE, kitsApi, type PlanRecord } from './api'
import { Catalog } from './Catalog'
import { type Origin, resultsLabel } from './registry'
import { InstallReview } from './InstallReview'
import { KitDetail } from './KitDetail'
import { RemoveReview } from './RemoveReview'
import type { KitsChange, KitsListing, Plan, PlanSummary } from './types'
import { UpdateReview } from './UpdateReview'

/** Same drill-in width as the Agents and Skills browser. */
const NARROW_BELOW = 760

const CLI_COMMAND = 'iii call directory::download-kit kit=<author>/<kit>'

export type KitsRoute =
  | { view: 'home' }
  | { view: 'kit'; kit: string; origin?: Origin }
  | { view: 'plan'; planId: string; origin?: Origin }
  | { view: 'install'; origin?: Origin }

/** What a pending plan would do, in words: "Install 1.2.0", "Update 1.1 → 1.2", "Remove 1.0". */
function planVerb(p: Pick<PlanSummary, 'kind' | 'from' | 'to'>): string {
  if (p.kind === 'install') return `Install ${p.to ?? ''}`
  if (p.kind === 'update') return `Update ${p.from ?? ''} → ${p.to ?? ''}`
  return `Remove ${p.from ?? ''}`
}

function installedKits({ kits }: KitsListing) {
  return kits.map(({ kit, version, files, workers, update }) => ({
    kit,
    version,
    files,
    workerCount: Object.keys(workers).length,
    available: update?.available,
  }))
}

export type KitOverview = Omit<KitsListing, 'kits'> & { kits: ReturnType<typeof installedKits> }

/** Library rows: plans waiting for a decision first, then installed kits. */
export function kitRows(listing: KitOverview): BrowserRow[] {
  const pending = listing.pending.map((p): BrowserRow => {
    const flags = [
      p.blocking ? 'blocked' : null,
      p.counts.conflicts ? countLabel(p.counts.conflicts, { one: 'conflict', other: 'conflicts' }) : null,
      p.warnings ? countLabel(p.warnings, { one: 'warning', other: 'warnings' }) : null,
    ].filter(Boolean)
    return {
      key: `plan:${p.plan_id}`,
      icon:
        p.kind === 'update' ? (
          <ArrowUpCircle aria-hidden />
        ) : p.kind === 'remove' ? (
          <Trash2 aria-hidden />
        ) : (
          <Clock aria-hidden />
        ),
      title: p.kit,
      description: [planVerb(p).trim(), ...flags].join(' · '),
      fine: '',
      group: 'review',
      groupLabel: 'Needs review',
      badge: 'review',
    }
  })
  const kits = listing.kits.map((k): BrowserRow => {
    const workers = k.workerCount
    const facts = [
      k.version,
      countLabel(k.files.agents, { one: 'agent', other: 'agents' }),
      countLabel(k.files.skills, { one: 'skill', other: 'skills' }),
      countLabel(workers, { one: 'worker', other: 'workers' }),
    ]
    return {
      key: `kit:${k.kit}`,
      icon: <Puzzle aria-hidden />,
      title: k.kit,
      description: facts.join(' · '),
      fine: '',
      group: 'installed',
      groupLabel: 'Installed',
      ...(k.available ? { badge: 'update' } : k.files.edited ? { badge: 'edited' } : {}),
    }
  })
  return [...pending, ...kits]
}

/** The Kits section: the library of plans and installed kits beside the open kit, plan or home. */
export function KitsView({
  host,
  nav,
  panelSide,
  route,
  onRoute,
  onOpenEntry,
  onCounts,
}: {
  host: Host
  nav: ReactNode
  panelSide: 'left' | 'right'
  route: KitsRoute
  onRoute: (route: KitsRoute) => void
  onOpenEntry: (collection: 'agents' | 'skills', key: string) => void
  onCounts?: (count: number, attention: number) => void
}) {
  const [details, setDetails] = useState<KitOverview | null>(null)
  const latest = useRef(0)
  const { data: kits, loading, error, fresh, refresh } = useWorkerLive({
    iii: host.iii,
    handlerId: 'iii::iii-directory-ui::kits-on-change::kits-view',
    sources: [KITS_ON_CHANGE],
    remember: ['directory::kits::list', 'installed'],
    fetch: async () => {
      const read = ++latest.current
      const result = await kitsApi(host).list()
      const installed = installedKits(result)
      if (read === latest.current) setDetails({ ...result, kits: installed })
      return installed
    },
    onEvent: (data, event) => ((event as KitsChange | null)?.op === 'progress' ? data : undefined),
  })
  const current = fresh && !error && details?.kits === kits ? details : null
  const listing = current ?? (kits ? { kits, pending: [], attention: 0, lock_path: '' } : null)
  const updateError = current?.updates_error ?? null
  const attention = current?.attention ?? 0
  useEffect(() => {
    onCounts?.(kits?.length ?? 0, attention)
  }, [kits, attention, onCounts])
  const updating = !current
  const [busy, setBusy] = useState<string | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [checking, setChecking] = useState(false)
  const [query, setQuery] = useState('')
  const [collapsed, setCollapsed] = usePaneState<string[]>('iii-directory:kits:collapsed', [])
  const install = (term = '') => onRoute({ view: 'install', origin: { query: term } })
  // A replanned apply lands on a new plan id; its reason rides along.
  const [notices, setNotices] = useState<Record<string, string>>({})
  const { ref, narrow } = useContainerNarrow({ below: NARROW_BELOW })
  const { confirm, dialog } = useConfirm()
  const searchRef = useRef<HTMLInputElement | null>(null)
  const api = kitsApi(host)

  /** Ask for a plan (install / update / removal), then open it. */
  const planThen = async (key: string, make: () => Promise<{ plan?: Plan; message: string; status: string }>) => {
    setBusy(key)
    setActionError(null)
    try {
      const out = await make()
      if (out.plan) onRoute({ view: 'plan', planId: out.plan.plan_id })
      else setActionError(out.message)
      refresh()
    } catch (e) {
      setActionError(errorText(e))
    } finally {
      setBusy(null)
    }
  }

  const checkUpdates = async () => {
    setChecking(true)
    setActionError(null)
    try {
      await api.checkUpdates()
    } catch (e) {
      setActionError(`Unable to check for updates: ${errorText(e)}`)
    } finally {
      setChecking(false)
      refresh()
    }
  }

  const reviewUpdate = (kit: string) => {
    const pending = listing?.pending.find((p) => p.kit === kit && p.kind === 'update')
    if (pending) onRoute({ view: 'plan', planId: pending.plan_id })
    else planThen(kit, () => api.planUpdate(kit))
  }

  const selectedKey = route.view === 'kit' ? `kit:${route.kit}` : route.view === 'plan' ? `plan:${route.planId}` : null
  const openRow = (key: string) => {
    if (key.startsWith('plan:')) onRoute({ view: 'plan', planId: key.slice(5) })
    else if (key.startsWith('kit:')) onRoute({ view: 'kit', kit: key.slice(4) })
  }

  const showSide = !narrow || route.view === 'home'
  const showMain = !narrow || route.view !== 'home'

  const sectionMenu = (
    <ShadcnDropdownMenu>
      <ShadcnDropdownMenuTrigger
        render={
          <ShadcnButton variant="ghost" size="icon-sm" aria-label="More kit actions">
            <Ellipsis aria-hidden />
          </ShadcnButton>
        }
      />
      <ShadcnDropdownMenuContent align="end" sideOffset={6} className="dir-menu">
        <ShadcnDropdownMenuGroup>
          <ShadcnDropdownMenuItem disabled={updating || checking} onClick={() => void checkUpdates()}>
            <RefreshCw aria-hidden />
            {checking ? 'Checking for updates…' : 'Check for updates'}
          </ShadcnDropdownMenuItem>
        </ShadcnDropdownMenuGroup>
      </ShadcnDropdownMenuContent>
    </ShadcnDropdownMenu>
  )

  return (
    <div className={`dir-browser${narrow ? ' narrow' : ''}${panelSide === 'right' ? ' right' : ''}`} ref={ref}>
      {dialog}
      {showSide ? (
        <PageSidebar
          label="kit list"
          side={panelSide}
          collapsible
          storageKey="iii-directory:library"
          defaultWidth={320}
          minWidth={260}
          narrow={narrow}
          className="dir-side"
          header={nav}
          collapsedActions={
            <ShadcnButton variant="ghost" size="icon-sm" aria-label="Install kit" onClick={() => install()}>
              <Plus aria-hidden />
            </ShadcnButton>
          }
        >
          {updating ? <small>{loading ? 'Updating…' : 'Could not refresh.'}</small> : null}
          <Library
            noun="kit"
            onRegistry={install}
            nounPlural="Kits"
            rows={listing ? kitRows(listing) : null}
            error={error && errorText(error)}
            onRetry={refresh}
            selected={selectedKey}
            onOpen={openRow}
            query={query}
            onQuery={setQuery}
            searchRef={searchRef}
            onCreate={() => install()}
            createLabel="Install kit"
            menu={sectionMenu}
            groupOrder={['review', 'installed']}
            collapsed={collapsed}
            onToggleGroup={(id) =>
              setCollapsed((current) => (current.includes(id) ? current.filter((g) => g !== id) : [...current, id]))
            }
            emptyTitle="No kits yet"
            emptyBody="Install one to add agents, skills and workers in one reviewed step."
          />
        </PageSidebar>
      ) : null}
      {showMain ? (
        <section className="dir-doc dir-kit-doc" aria-label="Kit">
          {!showSide && error ? (
            <div className="dir-notice" role="alert" data-tone="alert">
              <span>{errorText(error)}</span>
              <ShadcnButton variant="secondary" size="sm" onClick={refresh}>
                Try again
              </ShadcnButton>
            </div>
          ) : null}
          {actionError ? (
            <div className="dir-notice" role="alert" data-tone="alert">
              <span>{actionError}</span>
              <span className="dir-notice-actions">
                <ShadcnButton variant="ghost" size="sm" onClick={() => setActionError(null)}>
                  Dismiss
                </ShadcnButton>
              </span>
            </div>
          ) : null}
          {route.view === 'install' ? (
            <Catalog
              entry={route}
              updating={updating}
              host={host}
              listing={listing}
              initial={route.origin}
              refresh={refresh}
              onRoute={onRoute}
            />
          ) : route.view === 'plan' ? (
            <PlanScreen
              key={route.planId}
              updating={updating}
              host={host}
              planId={route.planId}
              origin={route.origin}
              onBack={() => onRoute(route.origin ? { view: 'install', origin: route.origin } : { view: 'home' })}
              onLater={() => {
                const origin = route.origin
                onRoute(origin ? { view: 'install', origin: { ...origin, detail: undefined } } : { view: 'home' })
              }}
              onRoute={onRoute}
              onOpenEntry={onOpenEntry}
              notice={notices[route.planId] ?? null}
              onNotice={(planId, message) => setNotices((n) => ({ ...n, [planId]: message }))}
              confirmDiscard={() =>
                confirm({
                  title: 'Discard this plan?',
                  description: 'Nothing was written, and you can plan it again any time.',
                  confirmLabel: 'Discard plan',
                  cancelLabel: 'Keep reviewing',
                })
              }
            />
          ) : route.view === 'kit' ? (
            <KitDetail
              key={route.kit}
              host={host}
              kit={route.kit}
              busy={busy}
              updating={updating}
              backLabel={route.origin && resultsLabel(route.origin.query)}
              onBack={() => onRoute(route.origin ? { view: 'install', origin: route.origin } : { view: 'home' })}
              onReviewUpdate={reviewUpdate}
              onRemove={(kit) => planThen(kit, () => api.remove(kit))}
              onOpenEntry={onOpenEntry}
            />
          ) : (
            <KitsHome listing={listing} updateError={updateError} onInstall={() => install()} />
          )}
        </section>
      ) : null}
    </div>
  )
}

/** Nothing open: what kits are, the one way in, and — out of the way — the
 * terminal route and where the lock file lives. */
function KitsHome({ listing, updateError, onInstall }: {
  listing: KitOverview | null
  updateError: string | null
  onInstall: () => void
}) {
  return (
    <div className="dir-doc-empty">
      <div className="dir-doc-empty-card">
        <h2 className="dir-doc-empty-title">Kits install agents, skills and workers together</h2>
        <p className="dir-doc-empty-body">
          A kit is published to the registry as <span className="dir-mono">author/kit</span>. Every install and update
          is reviewed here before anything is written.
        </p>
        <div className="dir-doc-empty-actions">
          <ShadcnButton size="sm" onClick={onInstall}>
            <Plus aria-hidden />
            Install kit
          </ShadcnButton>
        </div>
        {updateError ? (
          <p className="dir-doc-empty-fine" data-tone="alert">
            The last update check failed: {updateError}
          </p>
        ) : listing?.updates_checked_at ? (
          <p className="dir-doc-empty-fine">Updates checked {ago(listing.updates_checked_at)}</p>
        ) : null}
        <details className="dir-dev">
          <summary>For developers</summary>
          <div className="dir-dev-body">
            <p className="dir-dev-label">Install from a terminal</p>
            <CopyLine value={CLI_COMMAND} label="Copy command" />
            {listing?.lock_path ? (
              <>
                <p className="dir-dev-label">Lock file</p>
                <CopyLine value={listing.lock_path} label="Copy path" />
              </>
            ) : null}
          </div>
        </details>
      </div>
    </div>
  )
}

/** A mono value with a copy button (copy ⇄ copied cross-fade). */
function CopyLine({ value, label }: { value: string; label: string }) {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(false), 1400)
    return () => window.clearTimeout(timer)
  }, [copied])
  const copy = () =>
    void copyText(value).then((ok) => {
      if (!ok) return
      setCopied(true)
    })
  return (
    <div className="dir-dev-line">
      <code className="dir-mono">{value}</code>
      <Tooltip>
        <TooltipTrigger
          render={
            <ShadcnButton variant="ghost" size="icon-sm" aria-label={copied ? 'Copied' : label} onClick={copy}>
              <CopyGlyph copied={copied} />
            </ShadcnButton>
          }
        />
        <TooltipContent>{copied ? 'Copied' : label}</TooltipContent>
      </Tooltip>
    </div>
  )
}

/** Loads a plan and picks the screen for its kind. */
function PlanScreen({
  host,
  planId,
  updating,
  origin,
  onLater,
  onBack,
  onRoute,
  onOpenEntry,
  confirmDiscard,
  notice,
  onNotice,
}: {
  host: Host
  planId: string
  updating: boolean
  origin?: Origin
  onLater: () => void
  onBack: () => void
  onRoute: (route: KitsRoute) => void
  onOpenEntry: (collection: 'agents' | 'skills', key: string) => void
  confirmDiscard: () => Promise<boolean>
  notice: string | null
  onNotice: (planId: string, message: string) => void
}) {
  const [request, setRequest] = useState({ planId })
  const [checking, setChecking] = useState(true)
  const [record, setRecord] = useState<PlanRecord | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let cancelled = false
    setChecking(true)
    setError(null)
    kitsApi(host)
      .plan(request.planId)
      .then((r) => {
        if (!cancelled) {
          setChecking(false)
          setRecord(r)
          setError(null)
        }
      })
      .catch((e) => {
        if (!cancelled) {
          setChecking(false)
          setError(errorText(e))
        }
      })
    return () => {
      cancelled = true
      setChecking(true)
    }
  }, [host, request])

  const missing = error?.includes('D512 not_found')
  const retry = (
    <Button variant="ghost" size="sm" onClick={() => setRequest({ planId })}>
      Try again
    </Button>
  )
  if (error && (missing || !record)) {
    return (
      <div className="dir-ui-kit-screen">
        <div className="dir-ui-kit-scroll">
          <StatusPanel
            variant="warn"
            headline={missing ? 'This plan is no longer available.' : 'Unable to load this plan.'}
            detail={error}
            action={
              <>
                {!missing && retry}
                <Button variant="ghost" size="sm" onClick={onBack}>
                  {origin ? origin.detail?.id ?? resultsLabel(origin.query) : 'Back to kits'}
                </Button>
              </>
            }
          />
        </div>
      </div>
    )
  }
  if (!record) {
    return (
      <div className="dir-ui-kit-screen">
        <div className="dir-ui-kit-scroll dir-ui-loading" aria-hidden>
          <Skeleton style={{ width: '50%' }} />
          <Skeleton style={{ width: '80%' }} />
          <Skeleton style={{ width: '65%' }} />
        </div>
      </div>
    )
  }
  const discard = async () => {
    if (!(await confirmDiscard())) return
    await kitsApi(host)
      .discard(planId)
      .catch(() => undefined)
    onBack()
  }
  const replanned = (plan: Plan, message: string) => {
    onNotice(plan.plan_id, message)
    onRoute({ view: 'plan', planId: plan.plan_id, origin })
  }
  const common = {
    host,
    updating: updating || checking || !!error,
    record,
    onBack,
    onLater,
    backLabel: origin && (origin.detail?.id ?? resultsLabel(origin.query)),
    onDiscard: discard,
    onReplanned: replanned,
    onOpenProfile: (id: string) => onOpenEntry('agents', id),
    onOpenKit: (kit: string) => onRoute({ view: 'kit', kit }),
    notice,
  }
  let review: ReactNode
  switch (record.plan.kind) {
    case 'install':
      review = <InstallReview {...common} />
      break
    case 'update':
      review = (
        <UpdateReview
          {...common}
          onIgnore={async () => {
            if (record.plan.to)
              await kitsApi(host)
                .ignore(record.plan.kit, record.plan.to)
                .catch(() => undefined)
            onBack()
          }}
        />
      )
      break
    case 'remove':
      review = <RemoveReview {...common} />
      break
  }
  return (
    <>
      {error ? (
        <div className="dir-notice" role="alert" data-tone="alert">
          <span>{error}</span>
          {retry}
        </div>
      ) : null}
      {review}
    </>
  )
}
