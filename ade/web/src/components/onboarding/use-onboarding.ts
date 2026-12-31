import { useCallback, useEffect, useRef, useState } from 'react'
import { isFunctionNotFound } from '@/lib/errors'
import { subscribeObserved } from '@/lib/observe-events'
import {
  detectKeys,
  installedWorkerNames,
  readableError,
  readConsoleConfig,
  readJudgeProvider,
  readKeylessJudges,
  readProviderStates,
  runStep,
  SignInRequiredError,
  scanMachine,
} from '@/lib/onboarding/api'
import {
  type DeviceProvider,
  JUDGE_HUB_WORKER,
  JUDGE_OPTIONS,
  KEY_PROVIDERS,
  SECRETS_WORKER,
  SUBSCRIPTION_PROVIDERS,
} from '@/lib/onboarding/catalog'
import {
  BROWSER_WORKER,
  type ChromiumInstallOutcome,
  type ChromiumInstallProgress,
  type ChromiumState,
  chromiumMissing,
  describeProgress,
  followChromiumInstall,
  progressFraction,
  readChromiumState,
  setChromiumMissing,
} from '@/lib/onboarding/chromium'
import { discoverDeviceProviders } from '@/lib/onboarding/device-providers'
import { awaitFunctions } from '@/lib/onboarding/functions'
import {
  describeStep,
  type KeyDetection,
  type PlanStep,
  type ProviderState,
  servesUsableModels,
  stepDetail,
  type ToolScan,
} from '@/lib/onboarding/plan'
import { envFileName, getSecretsStatus } from '@/lib/secrets'

/** Which part of setup an action belongs to; each step shows its own. */
export type ActivityGroup = 'models' | 'browser' | 'judge'

export interface ActivityEntry {
  id: number
  group: ActivityGroup
  /** One plain sentence (`describeStep`). */
  title: string
  /** The engine operation behind it (`stepDetail`), shown in mono. */
  detail?: string
  /** `skipped`: the person moved on from a slow step ("Skip for now"). */
  status: 'running' | 'done' | 'failed' | 'skipped'
  /** Live progress line while running; the outcome once finished. */
  note?: string
  progress?: number
  /** When the step started (ms since epoch), for "taking longer". */
  startedAt?: number
  /** When `note` last changed, for its seconds counter. */
  noteAt?: number
  /** Workers this entry added, for the summary. */
  workers?: string[]
}

/** Looks again after a run that left a provider it did not touch serving
 * nothing, this far apart. */
const SETTLE_LOOKS = 4
const SETTLE_MS = 2_000

/** Providers serving usable models in `snapshot`, by id. */
function servingProviders(snapshot: MachineSnapshot): Set<string> {
  return new Set(
    (snapshot.providers ?? [])
      .filter(servesUsableModels)
      .map((provider) => provider.id),
  )
}

/** A step running longer than this offers "Skip for now". */
export const SLOW_STEP_MS = 30_000
/** Worker changes arrive in bursts (a compose add brings several): one scan after they settle. */
const WORKERS_SETTLE_MS = 1_500

/** The outcome error of a Chromium download the person skipped. */
export const SKIPPED = 'skipped'

export interface MachineSnapshot {
  tools: ToolScan[] | null
  toolsError: string | null
  providers: ProviderState[] | null
  providersError: string | null
  /**
   * `null` when the secrets worker is not running to look (it comes with
   * llm-router, so only a project set up before that lacks it).
   */
  detections: KeyDetection[] | null
  /** The secrets worker's env file, by name (`.env` unless configured). */
  envFile: string
  installed: ReadonlySet<string>
  /**
   * The judge hub's `provider`: `null` when Judge is not set up or has none,
   * `undefined` when the hub runs but the read failed (unknown).
   */
  judgeProvider: string | null | undefined
  /** Hosted judges that run without a key (Jev, brought in by the hub). */
  judgeKeyless: ReadonlySet<string>
  consoleConfig: Record<string, unknown> | null
  /**
   * The providers whose running worker signs in with a device code from
   * here, as the engine's function registry lists them (`login::start` and
   * `login::poll`): the source of truth over the catalog once a worker runs.
   */
  deviceProviders: readonly DeviceProvider[]
  /**
   * Chromium where the browser worker runs; `null` when no browser worker
   * is installed, or it was not read yet.
   */
  browser: ChromiumState | null
  browserError: string | null
  /**
   * Functions a read needed that no worker has registered yet (the stack
   * just started, or setup added the worker a moment ago): the scan reads
   * again by itself once they register. Who is being waited on, for the
   * steps to say.
   */
  waitingFor: string[]
}

const EMPTY: MachineSnapshot = {
  tools: null,
  toolsError: null,
  providers: null,
  providersError: null,
  detections: null,
  envFile: envFileName(null),
  installed: new Set(),
  judgeProvider: null,
  judgeKeyless: new Set(),
  consoleConfig: null,
  deviceProviders: [],
  browser: null,
  browserError: null,
  waitingFor: [],
}

const PROVIDER_WORKERS = new Map(
  [...SUBSCRIPTION_PROVIDERS, ...KEY_PROVIDERS].map((provider) => [
    provider.providerId,
    provider.worker,
  ]),
)

/**
 * The router learns that a provider went away only when a dispatch fails or
 * it restarts, so a worker removed a minute ago still reads as available
 * with its whole catalog. The engine's worker list is the truth: a known
 * provider whose worker is not connected is not connected.
 */
export function withWorkerPresence(
  providers: readonly ProviderState[],
  installed: ReadonlySet<string> | null,
): ProviderState[] {
  if (!installed || installed.size === 0) return [...providers]
  return providers.map((provider) => {
    const worker = PROVIDER_WORKERS.get(provider.id)
    return worker && !installed.has(worker)
      ? { ...provider, available: false, modelCount: 0 }
      : provider
  })
}

/**
 * Chat models the router serves right now from providers whose worker is
 * connected and whose models are usable (`servesUsableModels`) — the
 * wizard's own reading. An unconfigured key provider can still list models,
 * but the picker cannot use them, so they do not count. Throws when the
 * router or the engine cannot answer.
 */
export async function connectedModelCount(): Promise<number> {
  const [providers, installed] = await Promise.all([
    readProviderStates(),
    installedWorkerNames(),
  ])
  return withWorkerPresence(providers, installed)
    .filter(servesUsableModels)
    .reduce((sum, provider) => sum + provider.modelCount, 0)
}

/** Every env var the wizard can reuse: provider keys and the hosted judge's. */
export const DETECTED_KEY_NAMES = [
  ...KEY_PROVIDERS.map((provider) => provider.envVar),
  ...JUDGE_OPTIONS.flatMap((option) => (option.envVar ? [option.envVar] : [])),
]

function without(set: ReadonlySet<string>, value: string): ReadonlySet<string> {
  if (!set.has(value)) return set
  const next = new Set(set)
  next.delete(value)
  return next
}

async function settle<T>(
  promise: Promise<T>,
): Promise<{ value: T | null; error: string | null; missing: boolean }> {
  try {
    return { value: await promise, error: null, missing: false }
  } catch (error) {
    return {
      value: null,
      error: readableError(error),
      // The worker is not registered (yet): not an error worth showing.
      missing: isFunctionNotFound(error),
    }
  }
}

/** The functions each scan read calls, for the wait when one is missing. */
const SCAN_FUNCTIONS = {
  tools: ['ade::onboarding::scan'],
  providers: ['router::provider::list', 'router::models::list'],
  detections: ['secrets::detect'],
  secrets: ['secrets::status'],
} as const

/**
 * The wizard's live view of the machine plus the log of everything it did.
 * `run` executes a plan one step at a time and records each step as an
 * activity entry the user watches — the transparency the wizard promises.
 */
export function useOnboarding(
  enabled: boolean,
  /** Called after a plan ran, so the rest of the ADE picks up new models. */
  onSettled?: () => void,
) {
  const [snapshot, setSnapshot] = useState<MachineSnapshot>(EMPTY)
  /** The latest snapshot, for a run that started on an older render. */
  const snapshotRef = useRef<MachineSnapshot>(EMPTY)
  const [scanning, setScanning] = useState(false)
  const [activity, setActivity] = useState<ActivityEntry[]>([])
  const [running, setRunning] = useState<ActivityGroup | null>(null)
  /**
   * Providers whose own sign-in a run found rejected: their rows offer a
   * new sign-in instead of connecting again, until it lands or a scan
   * finds the local sign-in again.
   */
  const [signInNeeded, setSignInNeeded] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  const nextId = useRef(1)
  const onSettledRef = useRef(onSettled)
  onSettledRef.current = onSettled
  const cancel = useRef({ cancelled: false })
  /** Ends the step running now, if any, and moves on to the next one. */
  const skipCurrent = useRef<(() => void) | null>(null)
  /** The registry wait a scan left running, so one scan never starts two. */
  const registryWait = useRef<Promise<void> | null>(null)

  const refresh = useCallback(async () => {
    setScanning(true)
    const [tools, providers, installed, consoleConfig, devices] =
      await Promise.all([
        settle(scanMachine()),
        settle(readProviderStates()),
        settle(installedWorkerNames()),
        readConsoleConfig(),
        // A registry that cannot be read offers the catalog's sign-ins.
        discoverDeviceProviders().catch(() => [] as DeviceProvider[]),
      ])
    const names = installed.value ?? new Set<string>()
    const hostedJudges = JUDGE_OPTIONS.filter(
      (option) => option.envVar !== undefined && names.has(option.worker),
    )
    const [detections, secrets, browser, judgeProvider, judgeKeyless] =
      await Promise.all([
        names.has(SECRETS_WORKER)
          ? settle(detectKeys(DETECTED_KEY_NAMES))
          : { value: null, error: null, missing: false },
        names.has(SECRETS_WORKER)
          ? settle(getSecretsStatus())
          : { value: undefined, error: null, missing: false },
        names.has(BROWSER_WORKER)
          ? settle(readChromiumState())
          : { value: null, error: null, missing: false },
        names.has(JUDGE_HUB_WORKER) ? readJudgeProvider() : null,
        hostedJudges.length > 0
          ? readKeylessJudges(hostedJudges).catch(() => new Set<string>())
          : new Set<string>(),
      ])
    if (browser.value) setChromiumMissing(chromiumMissing(browser.value))
    // A read whose function nobody has registered yet is not a failure:
    // the worker is still starting. Say who is awaited, observe the
    // registry, and scan again once it registers.
    const waitingFor = [
      ...(tools.missing ? SCAN_FUNCTIONS.tools : []),
      ...(providers.missing ? SCAN_FUNCTIONS.providers : []),
      ...(detections.missing ? SCAN_FUNCTIONS.detections : []),
      ...(secrets.missing ? SCAN_FUNCTIONS.secrets : []),
    ]
    const next: MachineSnapshot = {
      tools: tools.value ?? [],
      toolsError: tools.missing ? null : tools.error,
      providers: providers.value
        ? withWorkerPresence(providers.value, installed.value)
        : null,
      providersError: providers.missing ? null : providers.error,
      detections: detections.value,
      envFile: envFileName(secrets.value?.env_file),
      installed: names,
      judgeProvider,
      judgeKeyless,
      consoleConfig,
      deviceProviders: devices,
      browser: browser.value,
      browserError: browser.error,
      waitingFor,
    }
    snapshotRef.current = next
    setSnapshot(next)
    setScanning(false)
    if (waitingFor.length > 0 && !registryWait.current) {
      const token = cancel.current
      registryWait.current = awaitFunctions(waitingFor, { signal: token })
        .then(() => {
          registryWait.current = null
          if (!token.cancelled) return refresh()
        })
        .catch((error: unknown) => {
          registryWait.current = null
          if (token.cancelled) return
          // The deadline: the worker never came. Say so where its reads
          // show, and stop waiting, so Scan again is the way on.
          const message = readableError(error)
          setSnapshot((current) => {
            const after = {
              ...current,
              waitingFor: [],
              toolsError: tools.missing ? message : current.toolsError,
              providersError: providers.missing
                ? message
                : current.providersError,
            }
            snapshotRef.current = after
            return after
          })
        })
        .then(() => undefined)
    }
    return next
  }, [])

  /**
   * Look at the machine again ("Scan again"). A CLI signed in again since
   * the run is worth one more Connect, so no sign-in is held against it.
   */
  const rescan = useCallback(async () => {
    setSignInNeeded(new Set())
    await refresh()
  }, [refresh])

  /** Read Chromium again (after installing it by hand), nothing else. */
  const checkChromium = useCallback(async () => {
    const browser = await settle(readChromiumState())
    if (browser.value) setChromiumMissing(chromiumMissing(browser.value))
    setSnapshot((current) => ({
      ...current,
      browser: browser.value ?? current.browser,
      browserError: browser.error,
    }))
    return browser.value
  }, [])

  useEffect(() => {
    if (!enabled) return
    void refresh()
  }, [enabled, refresh])

  // A worker added or removed elsewhere (another tab's Apply, a CLI
  // compose::add) shows up here without a Scan again — once the burst of
  // changes settles, and never over a run of this wizard's own.
  const runningRef = useRef(running)
  runningRef.current = running
  useEffect(() => {
    if (!enabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let off: (() => void) | undefined
    let gone = false
    void subscribeObserved(
      'engine::on-workers-changed',
      {},
      () => {
        clearTimeout(timer)
        timer = setTimeout(() => {
          if (runningRef.current === null) void refresh()
        }, WORKERS_SETTLE_MS)
      },
      { handler: 'iii::console::onboarding::workers-watch' },
    )
      .then((dispose) => {
        if (gone) dispose()
        else off = dispose
      })
      .catch(() => undefined)
    return () => {
      gone = true
      clearTimeout(timer)
      off?.()
    }
  }, [enabled, refresh])

  // A run keeps going when setup is closed — what it asked of the engine
  // finishes either way, and reopening shows where it got to — and stops
  // following only when the wizard itself goes away.
  useEffect(() => {
    const token = { cancelled: false }
    cancel.current = token
    return () => {
      token.cancelled = true
      skipCurrent.current?.()
    }
  }, [])

  const patch = useCallback((id: number, next: Partial<ActivityEntry>) => {
    setActivity((current) =>
      current.map((entry) =>
        entry.id !== id
          ? entry
          : {
              ...entry,
              ...next,
              // A new progress line restarts its seconds counter.
              ...(next.note !== undefined && next.note !== entry.note
                ? { noteAt: Date.now() }
                : {}),
            },
      ),
    )
  }, [])

  /** "Skip for now" on a slow step: end it and carry on with the next. */
  const skipStep = useCallback(() => skipCurrent.current?.(), [])

  /**
   * Run `steps` in order; stops at the first failure. Resolves to success.
   *
   * The waits for each provider's models are the exception: they run side by
   * side (one slow provider never holds the others up), and one that does not
   * connect — Codex installed but not signed in, say — never fails the run
   * while another serves models. It ends as a quiet "not connected" line,
   * its row offers the sign-in, and setup goes on with what works. Only when
   * none of them connects is that an error.
   */
  const run = useCallback(
    async (group: ActivityGroup, steps: readonly PlanStep[]) => {
      setRunning(group)
      const servingBefore = servingProviders(snapshotRef.current)
      const consoleConfig =
        snapshot.consoleConfig ?? (await readConsoleConfig())

      const skippers = new Set<() => void>()
      /** One step, logged. */
      const runOne = async (
        step: PlanStep,
      ): Promise<{ id: number; status: 'done' | 'skipped' | 'failed' }> => {
        const id = nextId.current++
        setActivity((current) => [
          ...current,
          {
            id,
            group,
            title: describeStep(step),
            detail: stepDetail(step),
            status: 'running',
            startedAt: Date.now(),
            workers: step.kind === 'add-workers' ? step.workers : undefined,
          },
        ])
        // Each step waits on its own token, so skipping one stops only its
        // waits; the wizard going away ends it the same way.
        const token = { cancelled: cancel.current.cancelled }
        let skip: () => void = () => undefined
        const skipped = new Promise<'skipped'>((resolve) => {
          skip = () => {
            token.cancelled = true
            resolve('skipped')
          }
        })
        // "Skip for now" ends every step still running (the provider waits
        // run together).
        skippers.add(skip)
        skipCurrent.current = () => {
          for (const each of [...skippers]) each()
        }
        try {
          const result = await Promise.race([
            runStep(step, {
              consoleConfig,
              signal: token,
              report: ({ note, progress }) => patch(id, { note, progress }),
            }),
            skipped,
          ])
          if (result === 'skipped') {
            // The skipped step may still finish on the engine; setup no
            // longer waits for it.
            patch(id, {
              status: 'skipped',
              note: 'skipped — setup moved on',
              progress: undefined,
            })
            return { id, status: 'skipped' }
          }
          patch(id, { status: 'done', note: result.note, progress: undefined })
          if (step.kind === 'wait-models') {
            setSignInNeeded((current) => without(current, step.providerId))
          }
          return { id, status: 'done' }
        } catch (error) {
          if (error instanceof SignInRequiredError) {
            const { providerId } = error
            setSignInNeeded((current) => new Set(current).add(providerId))
          }
          // A provider that did not connect stays quiet unless nothing did
          // (see below); anything else is an error at once.
          patch(id, {
            status: step.kind === 'wait-models' ? 'skipped' : 'failed',
            note:
              step.kind === 'wait-models'
                ? `not connected: ${readableError(error)}`
                : readableError(error),
            progress: undefined,
          })
          return { id, status: 'failed' }
        } finally {
          skippers.delete(skip)
          if (skippers.size === 0) skipCurrent.current = null
        }
      }

      let ok = true
      for (let index = 0; index < steps.length && ok; ) {
        const step = steps[index]
        if (step.kind !== 'wait-models') {
          const outcome = await runOne(step)
          if (outcome.status === 'failed') ok = false
          index += 1
          continue
        }
        // Every wait in a row, together.
        let end = index
        while (end < steps.length && steps[end].kind === 'wait-models') end++
        const outcomes = await Promise.all(
          steps.slice(index, end).map((wait) => runOne(wait)),
        )
        const connected = outcomes.some(
          (outcome) => outcome.status !== 'failed',
        )
        // Read afresh: the snapshot is from before the run, and a provider
        // it showed serving may have stopped since (no scan runs over a run).
        const servingNow =
          connected ||
          (await readProviderStates()
            .then((states) =>
              withWorkerPresence(states, snapshotRef.current.installed).some(
                servesUsableModels,
              ),
            )
            .catch(() => servingProviders(snapshotRef.current).size > 0))
        if (!connected && !servingNow) {
          // Nothing serves models: now it is an error worth showing.
          ok = false
          const batch = new Set(outcomes.map((outcome) => outcome.id))
          setActivity((current) =>
            current.map((entry) =>
              batch.has(entry.id) && entry.note?.startsWith('not connected: ')
                ? {
                    ...entry,
                    status: 'failed',
                    note: entry.note.slice('not connected: '.length),
                  }
                : entry,
            ),
          )
        }
        index = end
      }
      // A provider that served models before this run, and that the run did
      // not remove, reads as gone only while it re-registers (the router or
      // its worker restarting, a slow Keychain read): look again before the
      // step shows it disconnected. Signing in to one provider must not
      // appear to sign the others out.
      const removed = new Set(
        steps.flatMap((step) =>
          step.kind === 'remove-workers' ? step.workers : [],
        ),
      )
      const kept = [...servingBefore].filter(
        (id) => !removed.has(PROVIDER_WORKERS.get(id) ?? `provider-${id}`),
      )
      let after = await refresh()
      for (let look = 0; look < SETTLE_LOOKS; look++) {
        const serving = servingProviders(after)
        if (kept.every((id) => serving.has(id)) || cancel.current.cancelled) {
          break
        }
        await new Promise((resolve) => window.setTimeout(resolve, SETTLE_MS))
        after = await refresh()
      }
      setRunning(null)
      onSettledRef.current?.()
      return ok
    },
    [patch, refresh, snapshot.consoleConfig],
  )

  const [chromiumProgress, setChromiumProgress] =
    useState<ChromiumInstallProgress | null>(null)

  /**
   * Download Chromium for the browser worker, logged like any other setup
   * action, with every progress event kept for the step's progress bar.
   */
  const installChromium =
    useCallback(async (): Promise<ChromiumInstallOutcome> => {
      setRunning('browser')
      setChromiumProgress(null)
      const id = nextId.current++
      setActivity((current) => [
        ...current,
        {
          id,
          group: 'browser',
          title: 'Download Chromium',
          status: 'running',
          startedAt: Date.now(),
        },
      ])
      const abort = new AbortController()
      const token = cancel.current
      let skipped = false
      skipCurrent.current = () => {
        skipped = true
        abort.abort()
      }
      const outcome = await followChromiumInstall({
        signal: abort.signal,
        onProgress: (progress) => {
          if (token.cancelled) abort.abort()
          setChromiumProgress(progress)
          patch(id, {
            note: describeProgress(progress),
            progress: progressFraction(progress),
          })
        },
      })
      skipCurrent.current = null
      if (skipped && !outcome.ok) {
        patch(id, {
          status: 'skipped',
          note: 'skipped — setup moved on',
          progress: undefined,
        })
        await checkChromium()
        setRunning(null)
        return { ok: false, error: SKIPPED }
      }
      if (outcome.ok) {
        patch(id, {
          status: 'done',
          note: 'Chromium is ready',
          progress: undefined,
        })
      } else {
        patch(id, {
          status: 'failed',
          note: outcome.hint
            ? `${outcome.error} ${outcome.hint}`
            : outcome.error,
          progress: undefined,
        })
      }
      await checkChromium()
      setRunning(null)
      return outcome
    }, [checkChromium, patch])

  const judgeInstalled = snapshot.installed.has(JUDGE_HUB_WORKER)

  /** The newest snapshot, for a caller still on an older render. */
  const latest = useCallback(() => snapshotRef.current, [])

  return {
    snapshot,
    latest,
    scanning,
    refresh: rescan,
    activity,
    running,
    run,
    signInNeeded,
    skipStep,
    judgeInstalled,
    checkChromium,
    installChromium,
    chromiumProgress,
  }
}

export type OnboardingController = ReturnType<typeof useOnboarding>
