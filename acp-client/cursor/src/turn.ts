import { RequestError, type SessionUpdate } from '@agentclientprotocol/sdk'
import { fromCursor } from './errors.ts'
import type { CursorAgent, ModelSelection, RunResult, UserMessage } from './sdk.ts'
import { Updates } from './updates.ts'

/** How long a stopped run may take to say it is over. The worker waits 10 s for us, then ends the process. */
const STOP_MS = 8_000

export interface TurnRequest {
  agent: CursorAgent
  cwd: string
  message: string | UserMessage
  model: ModelSelection
  /** An earlier run never said it was over: it is ended before this one starts. */
  force: boolean
  /** Aborted when the person stops the turn, or with the error that ends the process. */
  stop: AbortSignal
  say: (update: SessionUpdate) => Promise<void>
}

export interface TurnEnd {
  stopReason: 'end_turn' | 'cancelled'
  /** Whether the run itself ended; a stop that took too long leaves it open. */
  over: boolean
}

/** Resolves `ms` after `stop`; `clear` lets go of both. */
function giveUp(stop: AbortSignal, ms: number) {
  const { promise, resolve } = Promise.withResolvers<undefined>()
  let timer: NodeJS.Timeout | undefined
  const start = () => {
    timer = setTimeout(resolve, ms, undefined)
  }
  stop.addEventListener('abort', start, { once: true })
  const clear = () => {
    stop.removeEventListener('abort', start)
    clearTimeout(timer)
  }
  return { promise, clear }
}

function stopped(stop: AbortSignal, over: boolean): TurnEnd {
  if (stop.reason instanceof RequestError) throw stop.reason
  return { stopReason: 'cancelled', over }
}

/** What an update shows; one that can't be read shows nothing and ends nothing. */
function read(updates: Updates, update: unknown): SessionUpdate | undefined {
  try {
    return updates.read(update)
  } catch (error) {
    console.error('update:', String(error))
    return undefined
  }
}

/** Runs one message to its end. Throws an ACP error with Cursor's sentence when it fails. */
export async function runTurn({ agent, cwd, message, model, force, stop, say }: TurnRequest): Promise<TurnEnd> {
  const updates = new Updates(cwd)
  let listening = true
  const onDelta = async ({ update }: { update: unknown }) => {
    if (!listening) return
    const shown = read(updates, update)
    // Waited for, so a slow reader slows the run down instead of filling memory.
    if (shown) await say(shown).catch(() => {})
  }
  const run = async (): Promise<RunResult> => {
    const started = await agent.send(message, { model, onDelta, ...(force ? { local: { force } } : {}) })
    const cancel = () => {
      started.cancel().catch((error) => console.error('cancel:', fromCursor(error).message))
    }
    if (stop.aborted) cancel()
    else stop.addEventListener('abort', cancel, { once: true })
    return started.wait()
  }
  const late = giveUp(stop, STOP_MS)
  try {
    const result = await Promise.race([run(), late.promise])
    if (stop.aborted) return stopped(stop, result !== undefined)
    if (result?.status === 'error') throw result.error
    return { stopReason: result?.status === 'cancelled' ? 'cancelled' : 'end_turn', over: true }
  } catch (error) {
    // A stop may end the run with an error of its own.
    if (stop.aborted) return stopped(stop, true)
    throw fromCursor(error)
  } finally {
    listening = false
    late.clear()
  }
}
