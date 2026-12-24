import { useSyncExternalStore } from 'react'
import {
  harnessDeclaration,
  RUNNING_STATES,
  startHarnessInCompose,
} from '@/hooks/use-harness-status'
import { getIiiClient } from '@/lib/iii-client'
import {
  addWorkersWithProgress,
  installedWorkerNames,
  readableError,
  waitForWorkers,
} from '@/lib/onboarding/api'
import { awaitFunctions } from '@/lib/onboarding/functions'
import { getExtPage, whenExtPage } from '@/lib/ui-slots'

/**
 * Bring the IDE when a file is clicked and its page is not there: the `ide`
 * worker was never added, was stopped, or is still coming up.
 */
const IDE = 'ide'
/** How long the IDE's page may take to load once its worker runs. */
const PAGE_TIMEOUT_MS = 60_000
/** How often Compose is asked whether a starting IDE is still up. */
const WATCH_MS = 5_000

/** `coming`: it runs or is starting, only its page is not here yet. */
export type IdeState = 'ready' | 'coming' | 'stopped' | 'absent'

let note: string | null = null
const listeners = new Set<() => void>()
let running: Promise<void> | null = null

function setNote(next: string | null) {
  note = next
  for (const listener of [...listeners]) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** What the IDE's setup is doing now, or null while none runs. */
export function useIdeSetupNote(): string | null {
  return useSyncExternalStore(
    subscribe,
    () => note,
    () => note,
  )
}

/** This project's `ide` in Compose; throws while Compose does not answer. */
async function declaration() {
  const client = await getIiiClient()
  const list = await client.call('compose::list', {}, { timeoutMs: 10_000 })
  return {
    client,
    declared: harnessDeclaration(list, IDE, client.connection),
  }
}

/** Throws when the engine or Compose does not say: nothing is offered then. */
export async function readIdeState(): Promise<IdeState> {
  if (getExtPage(IDE)) return 'ready'
  if (running) return 'coming'
  setNote('Checking the IDE')
  try {
    if ((await installedWorkerNames({ timeoutMs: 10_000 })).has(IDE))
      return 'coming'
    const { declared } = await declaration()
    if (!declared) return 'absent'
    return RUNNING_STATES.has(declared.state) ? 'coming' : 'stopped'
  } catch (error) {
    throw new Error(
      `Can't tell whether the IDE is installed. The engine or Compose, which runs this project's workers, did not answer: ${readableError(error)}`,
    )
  } finally {
    if (!running) setNote(null)
  }
}

/** Wait for the worker to connect, unless Compose says it went down again. */
async function started(): Promise<void> {
  const signal = { cancelled: false }
  let timer: ReturnType<typeof setInterval> | undefined
  const wentDown = new Promise<never>((_, reject) => {
    timer = setInterval(() => {
      declaration().then(
        ({ declared }) => {
          if (declared && !RUNNING_STATES.has(declared.state)) {
            reject(
              new Error(
                'The IDE stopped while it was starting. The Workers page has its log.',
              ),
            )
          }
        },
        () => {},
      )
    }, WATCH_MS)
  })
  try {
    await Promise.race([
      waitForWorkers([IDE], { report: () => {}, signal }),
      wentDown,
    ])
  } finally {
    clearInterval(timer)
    signal.cancelled = true
  }
}

async function bring(state: IdeState): Promise<void> {
  const report = (progress: { note?: string }) => {
    if (progress.note) setNote(progress.note)
  }
  if (state === 'stopped') {
    setNote('Starting the IDE')
    const { client, declared } = await declaration()
    if (!declared) throw new Error('The IDE is no longer in this project.')
    await startHarnessInCompose(client, declared.file, IDE)
  } else if (state === 'absent') {
    setNote('Adding the IDE')
    await awaitFunctions(['compose::add', 'compose::operation'], { report })
    await addWorkersWithProgress([IDE], report)
  }
  setNote('Waiting for the IDE to start')
  await started()
  setNote('Loading the IDE')
  if (!(await whenExtPage(IDE, PAGE_TIMEOUT_MS))) {
    throw new Error(
      'The IDE is running, but its page did not load. Its page may be turned off in the settings.',
    )
  }
}

/** Resolves once the IDE's page is here. Clicks meanwhile share one setup. */
export function bringIde(state: IdeState): Promise<void> {
  if (state === 'ready') return Promise.resolve()
  running ??= bring(state)
    .catch((error: unknown) => {
      throw new Error(readableError(error))
    })
    .finally(() => {
      running = null
      setNote(null)
    })
  return running
}
