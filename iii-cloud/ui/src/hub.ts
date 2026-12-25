import type { Host } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { EVENTS_FN, handoffPr, heldCall, signInRequired, workerError } from './model'
import { placeOf, stayOn } from './onScreen'
import type {
  AgentRun,
  ChangeEvent,
  Check,
  CheckSummary,
  Connection,
  Deploy,
  HeldCall,
  Production,
  Project,
  PullRequest,
  Run,
  SecretRequest,
  SendingDeploy,
  Status,
  WorkerError,
} from './types'

export type HubState = {
  status: Status | null
  error: string | null
  loaded: boolean
  checking: Record<string, number>
  /** A fresh read (pressed, or started by the page itself) is going. */
  refreshing: boolean
}

export type Hub = {
  get(): HubState
  subscribe(listener: () => void): () => void
  /** `coalesce`: a read already going answers it (focus and visibility fire together). A read asked after a write is never coalesced. */
  refresh(fresh?: boolean, coalesce?: boolean): Promise<void>
  /** The folder of the project in use alone, as git has it now. A read of the status that is going answers it. */
  look(): Promise<void>
  /**
   * A check of an environment is running: the page shows it for that environment everywhere, not only on the button
   * that asked. No `envId`: the environment is unknown, and it counts for every one.
   */
  checking(delta: 1 | -1, envId?: string): void
  /** When the page's last check of an environment ended (ms); 0: none yet. The worker's own continue to the agent follows within seconds. */
  checkEndedAt(envId: string): number
  record(kind: string, id: string): unknown
  recordVersion(): number
  /** The last `check` call's refusal for an environment, kept until the next check call or check record of it. */
  checkError(envId: string): WorkerError | null
  setCheckError(envId: string, error: WorkerError | null): void
  /**
   * The compose file picked with a change of source (the Change panel, first-time Confirm): the first check after it
   * sends it, and a retry after a refusal too; the page drops it once a check call is answered.
   */
  pickedManifest(envId: string): string | null
  setPickedManifest(envId: string, manifest: string | null): void
  /** The environment the latest `project::use` selected, until the next status. */
  selectedEnv(): string
  /** `project::use` succeeded; `envId` is the environment it returned. The worker says by `check_stale` that the latest check is of another source. */
  used(envId: string): void
  /** The person stopped the agent of this environment: nothing starts one by itself until they check or ask again. */
  stopped(envId: string): boolean
  markStopped(envId: string, on: boolean): void
}

// Small things the person did, kept past this hub (and a reload) in localStorage; the memory copy only serves a
// browser without storage.
const memory = new Map<string, string>()
const readKey = (key: string): string | null => {
  try {
    const v = localStorage.getItem(key)
    if (v !== null) return v
  } catch {
    // no storage: the memory copy below
  }
  return memory.get(key) ?? null
}
const writeKey = (key: string, value: string | null) => {
  if (value === null) memory.delete(key)
  else memory.set(key, value)
  try {
    if (value === null) localStorage.removeItem(key)
    else localStorage.setItem(key, value)
  } catch {
    // storage is best effort: the in-memory copy keeps this tab right
  }
}
const STOPPED = (envId: string) => `iii-cloud:stopped:${envId}`
const PICKED = (envId: string) => `iii-cloud:picked:${envId}`
const readStopped = (envId: string) => readKey(STOPPED(envId)) === '1'
const writeStopped = (envId: string, on: boolean) => writeKey(STOPPED(envId), on ? '1' : null)
/** Forget every remembered stop and pick: storage and memory (tests). */
export function clearHubStore() {
  const ours = (k: string) => /^iii-cloud:(stopped|picked):/.test(k)
  try {
    for (const k of Object.keys(localStorage).filter(ours)) localStorage.removeItem(k)
  } catch {
    // no storage
  }
  memory.clear()
}
/** Forget the memory copy only, as a reload does: what is left is what storage holds (tests). */
export function forgetHubMemory() {
  memory.clear()
}

const hubs = new WeakMap<Host, Hub>()
const bySort = (a: Deploy, b: Deploy) => Date.parse(b.created_at) - Date.parse(a.created_at)

const byTime = (a: CheckSummary, b: CheckSummary) => Date.parse(b.checked_at) - Date.parse(a.checked_at)
/** A check as `Status.checks` lists it. */
const inShort = (c: Check): CheckSummary => ({
  id: c.id,
  environment_id: c.environment_id,
  commit: c.commit,
  checked_at: c.checked_at,
  duration_ms: c.duration_ms,
  ready: c.ready,
  problems: c.problems.filter((p) => p.owner !== 'none').length,
  handoff_id: c.handoff_id ?? null,
  manifest: c.manifest ?? null,
})

/** Whether something is left out of a deployment's lines, or of what quotes them. */
function hides(d: Deploy): boolean {
  return !!d.unhidden || JSON.stringify([d.log_tail, d.failure]).includes('[redacted]')
}

/** A deployment of another environment than the one this screen is on: `deploys` is of that one alone. */
const isElsewhere = (s: Status, d: Deploy) => {
  const env = s.project?.environment?.id
  return !!env && !!d.environment_id && d.environment_id !== env
}

/** Applies one `iii-cloud::on-change` record to the status: upsert by kind and id. */
export function applyChange(s: Status, ev: ChangeEvent): Status {
  switch (ev.kind) {
    case 'connection':
      return { ...s, connection: ev.record as Connection }
    case 'project':
      return { ...s, project: ev.record as Project }
    case 'check': {
      const c = ev.record as Check
      const env = s.project?.environment?.id
      const current = !s.check || s.check.id === c.id || Date.parse(c.checked_at) >= Date.parse(s.check.checked_at)
      // `check_values_changed` stays as it is: whether another check is after the saved values is the worker's to say
      // (the hub reads the status again for it).
      const checks = s.checks && [inShort(c), ...s.checks.filter((x) => x.id !== c.id)].sort(byTime)
      return (!env || c.environment_id === env) && current ? { ...s, check: c, checks } : { ...s, checks }
    }
    case 'run': {
      const r = ev.record as Run
      // By the run's id: a check made without a run carries an earlier check's run, whose events name that check. A
      // new run of the shown check (same check, started no earlier) takes the place of the one shown.
      const shown = s.check?.run
      const ours = !!s.check && (shown ? shown.id === r.id : s.check.id === r.check_id)
      const newerRun =
        !!s.check && !!shown && s.check.id === r.check_id && Date.parse(r.started_at) >= Date.parse(shown.started_at)
      return s.check && (ours || newerRun) ? { ...s, check: { ...s.check, run: r } } : s
    }
    case 'secret': {
      const r = ev.record as SecretRequest
      const rest = s.secrets.filter((x) => x.id !== r.id)
      const next = [...rest, r].sort(
        (a, b) =>
          Number(b.state === 'waiting') - Number(a.state === 'waiting') ||
          Date.parse(b.asked_at) - Date.parse(a.asked_at),
      )
      return { ...s, secrets: next }
    }
    case 'agent': {
      const a = ev.record as AgentRun
      // Another environment's hand-off is not the selected environment's agent.
      const env = s.project?.environment?.id
      // Home's board reads `agents`: upsert by hand-off, keeping the path and project the event lacks.
      const old = s.agents?.find((x) => x.handoff_id === a.handoff_id)
      // The worker keeps one hand-off per environment: an older one of the same environment is replaced.
      const rest = (s.agents ?? []).filter(
        (x) => x.handoff_id !== a.handoff_id && !(a.environment_id && x.environment_id === a.environment_id),
      )
      // As the status lists them: a done hand-off of the selected environment only while its PR is open.
      const unlisted =
        a.state === 'done' &&
        !!a.environment_id &&
        a.environment_id === env &&
        !(a.pr_open ?? handoffPr(s)?.state === 'OPEN')
      const agents =
        a.state === 'stopped' || unlisted
          ? rest
          : [
              { ...a, path: a.path ?? old?.path, cloud_project_id: a.cloud_project_id ?? old?.cloud_project_id },
              ...rest,
            ]
      const next = { ...s, agents }
      return a.environment_id && env && a.environment_id !== env ? next : { ...next, agent: a }
    }
    case 'deploy': {
      const d = ev.record as Deploy
      if (isElsewhere(s, d)) {
        // It goes on step by step where it is listed; which ones are listed is the worker's to say.
        const running = s.running_deploys ?? []
        if (!running.some((r) => r.deploy.id === d.id)) return s
        return { ...s, running_deploys: running.map((r) => (r.deploy.id === d.id ? { ...r, deploy: d } : r)) }
      }
      return { ...s, deploys: [d, ...s.deploys.filter((x) => x.id !== d.id)].sort(bySort).slice(0, 20) }
    }
    case 'pull':
      return { ...s, pr: ev.record as PullRequest, pr_error: null }
    case 'sending': {
      const going = ev.record as SendingDeploy
      if (s.project?.environment?.id === going.environment_id) return { ...s, sending: going.commit }
      // One of another environment ends with its deployment there: a read of the status brings both together.
      if (!going.commit) return s
      const rest = s.sending_deploys?.filter((d) => d.environment_id !== going.environment_id) ?? []
      return { ...s, sending_deploys: [...rest, going] }
    }
    case 'production':
      return { ...s, production: (ev.record as Production).handoffs }
    default:
      return s
  }
}

/** One hub per tab: one `on` handler and one observer, shared by every mounted page and card. */
export function hubOf(host: Host): Hub {
  const known = hubs.get(host)
  if (known) return known
  let state: HubState = { status: null, error: null, loaded: false, checking: {}, refreshing: false }
  let version = 0
  let seq = 0
  const records = new Map<string, unknown>()
  const checkErrors = new Map<string, WorkerError>()
  let pendingEnv = ''
  const endedAt = new Map<string, number>()
  let pendingSeq = 0
  const listeners = new Set<() => void>()
  let dispose: (() => void) | null = null
  const emit = () => {
    for (const l of [...listeners]) l()
  }
  const set = (next: Partial<HubState>) => {
    state = { ...state, ...next }
    emit()
  }
  const remember = (kind: string, id: string, record: unknown) => {
    records.set(`${kind}:${id}`, record)
    version += 1
  }
  const revs = new Map<string, number>()
  const newest = (key: string) => revs.get(key) ?? 0
  const onEvent = (arrived: ChangeEvent) => {
    let ev = arrived
    if (!ev || typeof ev !== 'object' || !ev.kind) return
    // No project in use any more (it was removed): the whole status changes, so it is read again.
    if (!ev.record) {
      if (ev.kind === 'project') void hub.refresh(false)
      return
    }
    // Another screen, or an agent, took up a project: this screen stays on its own. Home lists the other one.
    const here = placeOf(host)
    if (here && ev.kind === 'project' && (ev.record as Project).environment?.id !== here) {
      void hub.refresh(false)
      return
    }
    // Events can arrive out of order: an older one would put back a stage or a log already past. A check's event
    // carries its run too: a run older than the last check's is dropped, and a check older than the last run keeps
    // its own fields (ready, problems) with the newer run. ponytail: a status read still replaces what events brought
    // since it was read.
    if (typeof ev.rev === 'number') {
      if (ev.kind === 'run') {
        // By the run's own id: the check that carries it may be an earlier one's (a quick check carries the newest run).
        const r = ev.record as Run
        if (ev.rev <= Math.max(newest(`run:${r.id}`), newest(`check:${r.check_id}`))) return
        revs.set(`run:${r.id}`, ev.rev)
      } else {
        if (ev.rev <= newest(`${ev.kind}:${ev.id}`)) return
        revs.set(`${ev.kind}:${ev.id}`, ev.rev)
        const carried = ev.kind === 'check' ? (ev.record as Check).run : null
        if (carried && ev.rev < newest(`run:${carried.id}`)) {
          const now = state.status?.check?.id === ev.id ? state.status.check : (records.get(`check:${ev.id}`) as Check)
          if (now?.run?.id === carried.id) ev = { ...ev, record: { ...(ev.record as Check), run: now.run } }
        }
      }
    }
    const was = records.get(`${ev.kind}:${ev.id}`)
    remember(ev.kind, ev.id, ev.record)
    // It doesn't say whose pull request it is: the status has this screen's.
    if (here && ev.kind === 'pull') {
      void hub.refresh(false)
      return
    }
    // A check that arrived (the agent's own, one that outlived the page's call) replaces a refusal kept for it.
    if (ev.kind === 'check') {
      const c = ev.record as Check
      checkErrors.delete(c.environment_id)
    }
    if (ev.kind === 'run') {
      const r = ev.record as Run
      const c = records.get(`check:${r.check_id}`) as Check | undefined
      if (c) remember('check', c.id, { ...c, run: r })
    }
    const before = state.status
    const after = before ? applyChange(before, ev) : before
    set({ status: after })
    // What no event brings: the pull request a deployment came from, merged here or elsewhere. A hidden tab reads all of
    // it when the person is back.
    if (before && ev.kind === 'deploy' && document.visibilityState === 'visible') {
      const { id, outcome } = ev.record as Deploy
      // One of another environment is in the lists of what runs, which the worker has as they are.
      if (isElsewhere(before, ev.record as Deploy)) {
        if ((was as Deploy | undefined)?.outcome !== outcome) void hub.refresh(false)
      } else if (before.deploys.find((d) => d.id === id)?.outcome !== outcome) void hub.refresh(true, true)
    }
    if (ev.kind === 'sending' && after === before) void hub.refresh(false)
    // Another check took the place of one locked by values saved after it: the lock stays until the worker's status
    // says whether the new check is after them.
    if (before?.check_values_changed && after?.check && after.check.id !== before.check?.id) void hub.refresh(false)
    // Anybody hears an event: what an agent may not read is hidden in its lines, and the status has them as they are.
    if (ev.kind === 'deploy' && hides(ev.record as Deploy)) void hub.refresh(false)
  }
  // One fresh read answers every coalescing `refresh(true, true)` that comes while it goes.
  let inflight: Promise<void> | null = null
  let reading = 0
  let looking = false
  // While the worker does not answer, the page asks again by itself: 2 s, 4 s, ... up to a minute.
  let retry: ReturnType<typeof setTimeout> | null = null
  let failures = 0
  const stopRetry = () => {
    if (retry) clearTimeout(retry)
    retry = null
  }
  const readStatus = async (fresh: boolean) => {
    const mine = ++seq
    try {
      // A worker that never answers must not leave the page wordless: 15 s for a plain read, 60 s for a refresh.
      const next = await host.iii.call<Status>('iii-cloud::status', fresh ? { refresh: true } : {}, {
        timeoutMs: fresh ? 60_000 : 15_000,
      })
      if (mine !== seq) return
      // The worker has nothing more of the project this screen was on: what the machine has in use, from here on.
      if (placeOf(host) && !next.project) {
        stayOn(host, '')
        return readStatus(fresh)
      }
      const inUse = next.project?.workspace && next.project.environment
      if (inUse && !placeOf(host)) stayOn(host, inUse.id)
      if (next.check) remember('check', next.check.id, next.check)
      if (next.check?.run) remember('run', next.check.run.id, next.check.run)
      for (const d of next.deploys) remember('deploy', d.id, d)
      for (const r of next.secrets) remember('secret', r.id, r)
      // The next status read after a `use` says what is selected, whatever it reports.
      if (mine > pendingSeq) pendingEnv = ''
      // A held refresh_error keeps the backoff growing; any other answer starts it over.
      if (!next.refresh_error) failures = 0
      stopRetry()
      set({ status: next, error: null, loaded: true })
      // iii cloud did not answer the worker: ask again on the same backoff, so the page recovers by itself.
      if (next.refresh_error && listeners.size && document.visibilityState === 'visible') {
        failures += 1
        retry = setTimeout(
          () => {
            retry = null
            if (listeners.size) void hub.refresh(true, true)
          },
          Math.min(60_000, 2000 * 2 ** (failures - 1)),
        )
      }
    } catch (err) {
      if (mine !== seq) return
      set({ error: errorMessage(err), loaded: true })
      if (listeners.size && !retry) {
        failures += 1
        retry = setTimeout(
          () => {
            retry = null
            if (listeners.size) void hub.refresh(false)
          },
          Math.min(60_000, 2000 * 2 ** (failures - 1)),
        )
      }
    }
  }
  const hub: Hub = {
    get: () => state,
    record: (kind, id) => records.get(`${kind}:${id}`),
    recordVersion: () => version,
    checkError: (envId) => checkErrors.get(envId) ?? null,
    setCheckError(envId, error) {
      if (error) checkErrors.set(envId, error)
      else if (!checkErrors.delete(envId)) return
      emit()
    },
    stopped: readStopped,
    markStopped: writeStopped,
    pickedManifest: (envId) => readKey(PICKED(envId)),
    setPickedManifest(envId, manifest) {
      if (readKey(PICKED(envId)) === manifest) return
      writeKey(PICKED(envId), manifest)
      emit()
    },
    selectedEnv: () => pendingEnv || (state.status?.project?.environment?.id ?? ''),
    used(envId) {
      stayOn(host, envId)
      pendingEnv = envId
      pendingSeq = seq
      emit()
    },
    checking(delta, envId = '') {
      if (delta < 0) endedAt.set(envId, Date.now())
      const n = Math.max(0, (state.checking[envId] ?? 0) + delta)
      const { [envId]: _, ...rest } = state.checking
      set({ checking: n ? { ...rest, [envId]: n } : rest })
    },
    checkEndedAt: (envId) => endedAt.get(envId) ?? 0,
    refresh(fresh = false, coalesce = false) {
      if (fresh && coalesce && inflight) return inflight
      const run = readStatus(fresh)
      if (!fresh) return run
      reading += 1
      set({ refreshing: true })
      const shared: Promise<void> = run.finally(() => {
        if (inflight === shared) inflight = null
        reading -= 1
        if (!reading) set({ refreshing: false })
      })
      inflight = shared
      return shared
    },
    async look() {
      if (looking || reading || !state.status?.project) return
      looking = true
      const asked = seq
      const now = await host.iii
        .call<CheckoutNow>('iii-cloud::project::checkout', {}, { timeoutMs: 15_000 })
        .catch(() => null)
      looking = false
      // A whole status read since, or another project in use, says more than this.
      const status = state.status
      const p = status?.project
      if (!now?.checkout || asked !== seq || !status || !p) return
      if (p.path !== now.path || (p.environment?.id ?? null) !== now.environment_id) return
      if (JSON.stringify(p.checkout) === JSON.stringify(now.checkout)) return
      set({ status: { ...status, project: { ...p, checkout: now.checkout } } })
    },
    subscribe(listener) {
      listeners.add(listener)
      if (listeners.size === 1) {
        // A card in the chat can mount before any page: it still needs the env names.
        if (!state.loaded) void hub.refresh(false)
        // Another tab stopped the agent or picked a file (`localStorage`): what this tab shows from it is read again.
        const onStorage = (e: StorageEvent) => {
          if (!e.key || e.key.startsWith('iii-cloud:')) emit()
        }
        window.addEventListener('storage', onStorage)
        const off = host.iii.on<ChangeEvent>(EVENTS_FN, onEvent)
        const unobserve = host.iii.observe('iii-cloud::on-change', `${EVENTS_FN}::${host.iii.browserId}`)
        dispose = () => {
          window.removeEventListener('storage', onStorage)
          unobserve()
          off()
        }
      }
      return () => {
        listeners.delete(listener)
        if (listeners.size === 0) {
          stopRetry()
          dispose?.()
          dispose = null
        }
      }
    },
  }
  hubs.set(host, hub)
  return hub
}

/** What `iii-cloud::project::checkout` answers. */
type CheckoutNow = {
  path: string
  environment_id: string | null
  checkout: NonNullable<Status['project']>['checkout']
}

/** How often a page that is looked at reads the folder again (its git alone), and all of it. */
const LOOK_EVERY = 5_000
const READ_EVERY = 60_000

/** While the page is on screen, a commit made in the folder shows in seconds, and what changed in iii cloud in a minute. */
export function useWatched(host: Host, visible: boolean) {
  useEffect(() => {
    if (!visible) return
    const hub = hubOf(host)
    const each = (ms: number, read: () => void) =>
      setInterval(() => document.visibilityState === 'visible' && read(), ms)
    const timers = [each(LOOK_EVERY, () => void hub.look()), each(READ_EVERY, () => void hub.refresh(true, true))]
    return () => timers.forEach(clearInterval)
  }, [host, visible])
}

/** A status the worker kept longer than this is read again from iii cloud when the page opens. */
const STALE_AFTER = 5 * 60_000

/**
 * The status, and a first read on mount. It stays current by the worker's `on-change` events; coming back to the
 * tab (visible again, or focused) reads it once more, the one thing the worker cannot push (a branch moved, a pull
 * request opened elsewhere). `refresh` is false for a page that only shows what it is told.
 */
export function useStatus(host: Host, { refresh }: { refresh: boolean }) {
  const hub = hubOf(host)
  const state = useSyncExternalStore(hub.subscribe, hub.get)
  useEffect(() => {
    // A status the worker kept from a while ago is not shown as current: it is read again from iii cloud. So is that of
    // one that started again and read nothing since.
    void hub.refresh(false).then(() => {
      const { status } = hub.get()
      if (!refresh || !status?.project) return
      const at = status.refreshed_at
      if (!at || Date.now() - Date.parse(at) > STALE_AFTER) void hub.refresh(true, true)
    })
    if (!refresh) return
    const back = () => {
      if (document.visibilityState === 'visible') void hub.refresh(true, true)
    }
    document.addEventListener('visibilitychange', back)
    window.addEventListener('focus', back)
    return () => {
      document.removeEventListener('visibilitychange', back)
      window.removeEventListener('focus', back)
    }
  }, [hub, refresh])
  return { ...state, refresh: hub.refresh }
}

type Pending = {
  pending: Omit<HeldCall, 'namespace'> & { namespace?: string | null; implicit_namespace?: string | null }
}

/**
 * The status, with what the call that waits for the person's OK would do. The worker's own status only says which call it
 * is, since any agent of the machine reads that; the approval gate tells the person the rest.
 */
export function useHeld(host: Host, status: Status | null): Status | null {
  const held = heldCall(status?.agent)
  const key = held ? `${held.session_id}/${held.function_call_id}/${held.pending_at}` : null
  const [read, setRead] = useState<{ key: string; call: HeldCall } | null>(null)
  useEffect(() => {
    if (!held || !key) return
    let on = true
    const { session_id, function_call_id, pending_at, function_id } = held
    const none: HeldCall = { session_id, function_call_id, pending_at, function_id, words: null }
    host.iii
      .call<Pending | null>('approval::get-pending', { session_id, function_call_id })
      .then((answer) => {
        const p = answer?.pending
        if (!p) return none
        const elsewhere = p.namespace && p.namespace !== p.implicit_namespace ? p.namespace : null
        // The hold that was read is the one to answer: the same call can be held again since.
        return {
          ...none,
          pending_at: p.pending_at,
          function_id: p.function_id,
          words: p.words || null,
          words_cut: p.words_cut,
          sends: p.sends,
          namespace: elsewhere,
        }
      })
      .catch(() => none)
      .then((call) => on && setRead({ key, call }))
    return () => {
      on = false
    }
  }, [host, key])
  return useMemo(
    () =>
      status?.agent && read && read.key === key
        ? { ...status, agent: { ...status.agent, approval: read.call } }
        : status,
    [status, read, key],
  )
}

/** A card's record: the first one it was handed, then the same record by id as the hub sees it. */
export function useRecord<T>(host: Host, kind: string, id: string, initial: T): T {
  const hub = hubOf(host)
  useSyncExternalStore(hub.subscribe, hub.recordVersion)
  return (hub.record(kind, id) as T | undefined) ?? initial
}

/** A check of this environment is running (an unknown environment's counts for all); no `envId`: any environment's. */
export function useChecking(host: Host, envId?: string): boolean {
  const hub = hubOf(host)
  return useSyncExternalStore(hub.subscribe, () => {
    const n = hub.get().checking
    return envId === undefined ? Object.keys(n).length > 0 : !!(n[envId] || n[''])
  })
}

/** The last refused `check` of an environment (kept after the card that asked is gone),  */
export function useCheckError(host: Host, envId: string): WorkerError | null {
  const hub = hubOf(host)
  return useSyncExternalStore(hub.subscribe, () => hub.checkError(envId))
}

export function useStatusSnapshot(host: Host): Status | null {
  const hub = hubOf(host)
  return useSyncExternalStore(hub.subscribe, () => hub.get()).status
}

/** A fresh read is going, whoever started it. */
export function useRefreshing(host: Host): boolean {
  const hub = hubOf(host)
  return useSyncExternalStore(hub.subscribe, () => hub.get().refreshing)
}

/** The worker stopped answering: the page shows the last status it had. */
export function useStale(host: Host): boolean {
  const hub = hubOf(host)
  return useSyncExternalStore(hub.subscribe, () => hub.get().error !== null)
}

/** Said next to a control `useLocked` disables. */
export const LOCKED_WHY = 'The page is out of date or signed out. Sign in or refresh first.'

/** Out of date, or iii cloud wants a fresh sign-in: deploy, rollback and every save stay locked. */
export const useLocked = (host: Host, status: Status) =>
  useStale(host) || (status.connection.status !== 'connected' && signInRequired(status))

const LONG = 20 * 60_000
/** Calls that read GitHub and fetch, or make the agent's copy: a large repository takes over a minute. */
const SLOW_SETUP = ['iii-cloud::project::create', 'iii-cloud::project::create_environment', 'iii-cloud::project::use']
/** `check` is answered within the worker's 240 s; just over 300 s is the page's wait. */
const CHECK_WAIT = 305_000

/** Runs one worker call at a time per key, keeping the busy key and the worker's error. */
/** A timeout or a lost connection: the worker may have done it already, so it is not a refusal. */
export { isTransportError } from './model'

const dialogKeys = new Map<string, string>()
/** The idempotency key of a write on one deployment ('retry', 'rollback'), kept outside the dialog so a reopened one after a timeout repeats the same write. */
export const dialogWriteKey = (action: string, deploymentId: string) => {
  const k = `${action}:${deploymentId}`
  if (!dialogKeys.has(k)) dialogKeys.set(k, crypto.randomUUID())
  return dialogKeys.get(k) as string
}
/** After a definitive answer (done, or a 4xx refusal): the next write is a new one. Anything else may have been done already, so the key stays. */
export const settleWriteKey = (action: string, deploymentId: string, err?: unknown) => {
  const status = (err as { status?: unknown } | undefined)?.status
  if (err === undefined || (typeof status === 'number' && status >= 400 && status < 500))
    dialogKeys.delete(`${action}:${deploymentId}`)
}

export function useActions(host: Host) {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<WorkerError | null>(null)
  // The refusal of the call that ended last, set the moment it ends: a caller that outlives a newer call reads its own.
  const lastFailure = useRef<WorkerError | null>(null)
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  const call = useCallback(
    async <T>(key: string, id: string, payload: Record<string, unknown> = {}): Promise<T | null> => {
      setBusy(key)
      setError(null)
      lastFailure.current = null
      const isCheck = id === 'iii-cloud::check'
      // The environment the call is for, taken now: the person may open another one before it ends.
      const checkEnv = isCheck ? hubOf(host).selectedEnv() : ''
      if (isCheck) {
        hubOf(host).checking(1, checkEnv)
        hubOf(host).setCheckError(checkEnv, null)
        // A new check is the person asking again: the agent may start on what it finds.
        hubOf(host).markStopped(checkEnv, false)
      }
      try {
        const out = await host.iii.call<T>(id, payload, {
          timeoutMs:
            id === 'iii-cloud::check'
              ? CHECK_WAIT
              : id === 'iii-cloud::deploy'
                ? LONG
                : SLOW_SETUP.includes(id)
                  ? 180_000
                  : 60_000,
        })
        // The pick was for this first check; a refused one (below) keeps it for the retry.
        if (isCheck) hubOf(host).setPickedManifest(checkEnv, null)
        // Every `project::use` goes through here. Its environment is the one the Project it returns says (the payload may
        // name none, or the worker may fall back to another); the callers that change the source say so.
        if (id === 'iii-cloud::project::use') {
          const named = (out as { environment?: { id?: string } | null } | null)?.environment?.id
          hubOf(host).used(
            named ?? (typeof payload.environment_id === 'string' ? payload.environment_id : hubOf(host).selectedEnv()),
          )
        }
        // The event also arrives over the hub; this keeps the page right if it does not.
        void hubOf(host).refresh(false)
        return out
      } catch (err) {
        const refused = workerError(err, errorCode(err), errorMessage(err))
        // Not a failure: the check is stored and the page already asks for the value; the run starts when it is saved.
        if (/^RUN_WAITS_FOR_/.test(refused.code)) {
          if (isCheck) hubOf(host).setPickedManifest(checkEnv, null)
          void hubOf(host).refresh(false)
          return null
        }
        lastFailure.current = refused
        if (alive.current) setError(refused)
        // The card that asked may be gone (the page went to the Deploy screen): the hub keeps the refusal.
        if (isCheck) hubOf(host).setCheckError(checkEnv, refused)
        return null
      } finally {
        if (isCheck) hubOf(host).checking(-1, checkEnv)
        if (alive.current) setBusy(null)
      }
    },
    [host],
  )
  return { busy, error, setError, lastFailure, call }
}
