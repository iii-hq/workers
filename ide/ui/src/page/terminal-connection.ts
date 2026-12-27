import { newId } from './new-id'
import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import type { LocalTerminalLease } from './terminal-leases'
import type {
  OutputListener,
  PtyOutputEvent,
  TerminalOutputRouter,
} from './terminal-output-router'
import type { PtySessionStatus } from './terminal-session-state'
import { mergeTerminalFrames, type TerminalFrame } from './terminal-stream'

interface PtyAttachResponse {
  access_key: string
  reconnect_token: string
  frames: TerminalFrame[]
  truncated: boolean
  next_sequence: number
  cwd: string
  status: PtySessionStatus
}

interface PtyOpenResponse {
  session_id: string
  access_key: string
  reconnect_token: string
  pid: number | null
  cwd: string
}

export interface ActivatedTerminalConnection {
  frames: TerminalFrame[]
  events: PtyOutputEvent[]
  requiresReplay: boolean
  replayThrough: number
}

export interface TerminalConnection {
  sessionId: string
  accessKey: string
  reconnectToken: string
  cwd: string
  status: PtySessionStatus
  truncated: boolean
  nextSequence: number
  activate(listener: OutputListener): ActivatedTerminalConnection
  unsubscribe(): void
}

interface ConnectTerminalSessionOptions {
  host: Host
  router: TerminalOutputRouter
  root: string
  lease: LocalTerminalLease | null
  requestId: string
  cols: number
  rows: number
  /**
   * The last frame the pane's terminal already shows: the attach replays only
   * what came after it. 0 (the default) replays everything the backend kept.
   */
  afterSequence?: number
  /** The page's chat: a new terminal is opened from it and belongs to it. */
  conversationId?: string | null
}

export interface ReclaimableTerminalLease extends LocalTerminalLease {
  update: (lease: LocalTerminalLease) => void
  remove: () => void
}

const CALL_TIMEOUT_MS = 5_000
const MAX_PENDING_OUTPUT_BYTES = 2 * 1024 * 1024
const MAX_PENDING_OUTPUT_EVENTS = 4096

function outputBytes(event: PtyOutputEvent): number {
  if (!event.data) return 0
  let padding = 0
  if (event.data.endsWith('==')) padding = 2
  else if (event.data.endsWith('=')) padding = 1
  return Math.floor((event.data.length * 3) / 4) - padding
}

function stopRoutingOutput(
  router: TerminalOutputRouter,
  connection: TerminalConnection,
): void {
  connection.unsubscribe()
  router.drain(connection.sessionId)
}

export function backendConfirmedSessionMissing(error: unknown): boolean {
  const message = errorMessage(error)
  return (
    message.includes('terminal session does not exist') ||
    message.includes('terminal session is closed') ||
    // A worker restart takes its sessions and its worker id with it, so a
    // lease saved by the previous process authenticates as another worker's.
    // The session is gone either way: recover it like any lost session
    // instead of leaving the pane on a credential error it cannot act on.
    terminalCredentialsRefused(error)
  )
}

/** The worker restarted, or another window has the terminal now. */
export function terminalCredentialsRefused(error: unknown): boolean {
  return errorMessage(error).includes(
    'terminal session credentials are invalid',
  )
}

/** The lease is no longer good: the terminal came back somewhere else since. */
export function terminalTakenElsewhere(error: unknown): boolean {
  return errorMessage(error).includes('terminal reconnect token is invalid')
}

const OPEN_ELSEWHERE = 'This terminal is open in another pane or browser.'

/** Taken elsewhere, and still on screen there. */
export function terminalOpenElsewhere(error: unknown): boolean {
  return errorMessage(error).includes(OPEN_ELSEWHERE)
}

/**
 * Take a terminal back without its token (`shell::pty::adopt`). The worker
 * refuses one that is on screen. An answer that got lost is asked for once
 * more with the same id: the worker may have handed the terminal over already,
 * and would refuse it to everybody, this page included.
 */
export async function adoptTerminalSession(
  host: Host,
  view: {
    session_id: string
    output_function_id: string
    cols: number
    rows: number
    after_sequence: number
  },
  requestId: string = newId(),
): Promise<PtyAttachResponse> {
  const adopt = () =>
    host.iii.call<PtyAttachResponse>(
      'shell::pty::adopt',
      { ...view, request_id: requestId },
      { timeoutMs: CALL_TIMEOUT_MS },
    )
  try {
    return await adopt().catch((error) => {
      // The worker's own words are an answer.
      if (errorMessage(error).includes('terminal session')) throw error
      return adopt()
    })
  } catch (error) {
    if (errorMessage(error).includes('terminal session is attached')) {
      throw new Error(OPEN_ELSEWHERE, { cause: error })
    }
    throw error
  }
}

export function legacyTerminalStorageKey(root: string): string {
  return `iii::shell-ui::terminal-leases::legacy::${root}`
}

export async function connectTerminalSession({
  host,
  router,
  root,
  lease,
  requestId,
  cols,
  rows,
  afterSequence = 0,
  conversationId = null,
}: ConnectTerminalSessionOptions): Promise<TerminalConnection> {
  let liveListener: OutputListener | null = null
  const pending: PtyOutputEvent[] = []
  let pendingBytes = 0
  let pendingTruncated = false
  const enqueue = (event: PtyOutputEvent) => {
    pending.push(event)
    pendingBytes += outputBytes(event)
    while (
      pending.length > MAX_PENDING_OUTPUT_EVENTS ||
      pendingBytes > MAX_PENDING_OUTPUT_BYTES
    ) {
      const removed = pending.shift()
      if (!removed) break
      pendingBytes -= outputBytes(removed)
      pendingTruncated = true
    }
  }
  const receive: OutputListener = (event) => {
    if (liveListener) {
      liveListener(event)
      return
    }
    enqueue(event)
  }
  let sessionId: string
  let accessKey: string
  let reconnectToken: string
  let cwd: string
  let status: PtySessionStatus
  let replay: TerminalFrame[]
  let truncated: boolean
  let nextSequence: number
  let unsubscribe: () => void

  if (lease) {
    sessionId = lease.sessionId
    unsubscribe = router.subscribe(sessionId, receive)
    for (const event of router.drain(sessionId)) enqueue(event)
    let attached: PtyAttachResponse
    try {
      attached = await host.iii.call<PtyAttachResponse>(
        'shell::pty::attach',
        {
          request_id: requestId,
          session_id: sessionId,
          reconnect_token: lease.reconnectToken,
          output_function_id: router.outputFunctionId,
          cols,
          rows,
          after_sequence: afterSequence,
        },
        { timeoutMs: 5_000 },
      )
    } catch (error) {
      try {
        if (!conversationId || !terminalTakenElsewhere(error)) throw error
        // Another pane of the chat had it since. Back here, it is taken back
        // the same way, unless that pane still shows it.
        attached = await adoptTerminalSession(
          host,
          {
            session_id: sessionId,
            output_function_id: router.outputFunctionId,
            cols,
            rows,
            after_sequence: afterSequence,
          },
          requestId,
        )
      } catch (failure) {
        unsubscribe()
        throw failure
      }
    }
    accessKey = attached.access_key
    reconnectToken = attached.reconnect_token
    cwd = attached.cwd
    status = attached.status
    replay = attached.frames
    truncated = attached.truncated
    nextSequence = attached.next_sequence
  } else {
    const opened = await host.iii.call<PtyOpenResponse>(
      'shell::pty::open',
      {
        request_id: requestId,
        cwd: root,
        cols,
        rows,
        output_function_id: router.outputFunctionId,
        ...(conversationId ? { conversation_id: conversationId } : {}),
      },
      { timeoutMs: 5_000 },
    )
    sessionId = opened.session_id
    accessKey = opened.access_key
    reconnectToken = opened.reconnect_token
    cwd = opened.cwd
    status = 'attached'
    replay = []
    truncated = false
    nextSequence = 1
    unsubscribe = router.subscribe(sessionId, receive)
    for (const event of router.drain(sessionId)) enqueue(event)
  }

  return {
    sessionId,
    accessKey,
    reconnectToken,
    cwd,
    status,
    truncated,
    nextSequence,
    activate(listener) {
      liveListener = listener
      const queued = pending.splice(0)
      const queuedFrames = queued.flatMap((event) =>
        event.data ? [{ sequence: event.sequence, data: event.data }] : [],
      )
      return {
        frames: pendingTruncated
          ? replay
          : mergeTerminalFrames(replay, queuedFrames, afterSequence),
        events: queued.filter((event) => event.eof),
        requiresReplay: pendingTruncated,
        replayThrough: Math.max(0, nextSequence - 1),
      }
    },
    unsubscribe,
  }
}

export async function disposeTerminalConnection(
  host: Host,
  router: TerminalOutputRouter,
  connection: TerminalConnection,
): Promise<void> {
  stopRoutingOutput(router, connection)
  await host.iii.call('shell::pty::detach', {
    session_id: connection.sessionId,
    access_key: connection.accessKey,
  })
}

export async function closeTerminalConnection(
  host: Host,
  router: TerminalOutputRouter,
  connection: TerminalConnection,
): Promise<void> {
  stopRoutingOutput(router, connection)
  await host.iii.call('shell::pty::close', {
    session_id: connection.sessionId,
    access_key: connection.accessKey,
  })
}

/**
 * End the shell behind a lease that no pane is connected with. The lease can
 * be stale, because the terminal was on screen elsewhere since. Closed by hand,
 * it is ended all the same, unless it still is on screen there.
 */
export async function reclaimTerminalLease(
  host: Host,
  router: TerminalOutputRouter,
  lease: ReclaimableTerminalLease,
  { byHand = false }: { byHand?: boolean } = {},
): Promise<string | null> {
  const unsubscribe = router.subscribe(lease.sessionId, () => undefined)
  router.drain(lease.sessionId)
  try {
    // The attach is only for the access key the close needs: past every
    // sequence, the backend replays nothing (and reports nothing truncated).
    const view = {
      session_id: lease.sessionId,
      output_function_id: router.outputFunctionId,
      cols: 80,
      rows: 24,
      after_sequence: Number.MAX_SAFE_INTEGER,
    }
    const attached = await host.iii
      .call<PtyAttachResponse>(
        'shell::pty::attach',
        { ...view, reconnect_token: lease.reconnectToken },
        { timeoutMs: CALL_TIMEOUT_MS },
      )
      .catch((error) => {
        if (!byHand || !terminalTakenElsewhere(error)) throw error
        return adoptTerminalSession(host, view)
      })
    let warning: string | null = null
    try {
      lease.update({
        paneId: lease.paneId,
        sessionId: lease.sessionId,
        reconnectToken: attached.reconnect_token,
        lastSequence: lease.lastSequence,
      })
    } catch (error) {
      warning = errorMessage(error)
    }
    await host.iii.call(
      'shell::pty::close',
      {
        session_id: lease.sessionId,
        access_key: attached.access_key,
      },
      { timeoutMs: CALL_TIMEOUT_MS },
    )
    try {
      lease.remove()
    } catch (error) {
      warning = warning
        ? `${warning}; ${errorMessage(error)}`
        : errorMessage(error)
    }
    return warning
  } catch (error) {
    const openElsewhere = terminalOpenElsewhere(error)
    // Its token is spent, and nobody asked to end the terminal it was for.
    const spent = !byHand && terminalTakenElsewhere(error)
    if (!backendConfirmedSessionMissing(error) && !openElsewhere && !spent) {
      throw error
    }
    try {
      lease.remove()
      return openElsewhere ? `${OPEN_ELSEWHERE} It keeps running there.` : null
    } catch (storageError) {
      return errorMessage(storageError)
    }
  } finally {
    unsubscribe()
    router.drain(lease.sessionId)
  }
}
