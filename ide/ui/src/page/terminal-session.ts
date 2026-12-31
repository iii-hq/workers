import type { Host } from '@iii-dev/console-ui'
import { useTerminalFontSize } from '@iii-workers/terminal-font'
import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from 'react'
import { errorMessage } from '@iii-dev/console-ui/format'
import { createOutputGap, type OutputGap } from './output-gap'
import {
  backendConfirmedSessionMissing,
  closeTerminalConnection,
  connectTerminalSession,
  disposeTerminalConnection,
  legacyTerminalStorageKey,
  reclaimTerminalLease,
  terminalCredentialsRefused,
  terminalOpenElsewhere,
  terminalTakenElsewhere,
  type TerminalConnection,
} from './terminal-connection'
import type { ChatRef } from './chat-terminals'
import {
  type LocalTerminalLease,
  loadRecoverableTerminalLeases,
  removeRecoverableTerminalLease,
  saveRecoverableTerminalLease,
} from './terminal-leases'
import {
  createTerminalOutputRouter,
  type PtyOutputEvent,
  terminalOutputRouterHost,
  type TerminalOutputRouter,
} from './terminal-output-router'
import { type OpenTerminalFile, terminalFiles } from './terminal-files'
import { isTerminalPageKey } from './terminal-keys'
import { takeTerminalStartupCommand } from './terminal-startup'
import {
  createSharedView,
  mayTakeFocus,
  sharedTerminalComponent,
  type TerminalView,
} from './terminal-view'
import {
  createTerminalConnectionCoordinator,
  createTerminalSessionState,
  exitedStatus,
  normalizeTerminalDimensions,
  REPLAY_TRUNCATION_NOTICE,
  reduceTerminalLease,
  reduceTerminalSessionState,
  shouldDetachStaleConnection,
  type TerminalConnectionCoordinator,
  type TerminalStatus,
} from './terminal-session-state'
import { terminalAnsiPalette } from './terminal-palette'
import {
  filterReplayedQueries,
  resolveReplayCarry,
} from './terminal-replay-filter'
import { bufferTerminalFrame, type TerminalFrame } from './terminal-stream'

const NO_BYTES = new Uint8Array(0)

export type {
  ActivatedTerminalConnection,
  ReclaimableTerminalLease,
  TerminalConnection,
} from './terminal-connection'
export type {
  PtySessionStatus,
  TerminalLeaseAction,
  TerminalSessionAction,
  TerminalSessionState,
  TerminalStatus,
} from './terminal-session-state'
export {
  closeTerminalConnection,
  connectTerminalSession,
  createTerminalConnectionCoordinator,
  createTerminalSessionState,
  disposeTerminalConnection,
  legacyTerminalStorageKey,
  normalizeTerminalDimensions,
  REPLAY_TRUNCATION_NOTICE,
  reclaimTerminalLease,
  reduceTerminalLease,
  reduceTerminalSessionState,
  shouldDetachStaleConnection,
}

export interface TerminalSessionOptions {
  paneId: string
  root: string
  visible: boolean
  router: TerminalOutputRouter | null
  leaseStore: Storage | null
  storageKey?: string
  connectionCoordinator?: TerminalConnectionCoordinator
  chatRef?: ChatRef
  /** Shows a file that was clicked in the output. */
  openFile?: OpenTerminalFile
}

interface LegacyTerminalSessionOptions {
  host: Host
  root: string
  branch: string | null
  jobIds: string[]
  onJobIdsChange: (ids: string[]) => void
}

interface ActiveTerminalSession {
  generation: number
  sessionId: string
  accessKey: string
  reconnectToken: string
  lastSequence: number
  unsubscribe: () => void
  /** Keyboard input for this session, coalesced while a write is in flight. */
  write: (data: Uint8Array) => void
}

export type UnmountTerminalSession = Omit<
  ActiveTerminalSession,
  'generation' | 'write'
>

export interface TerminalSession {
  /** Shows a match of the query; null where this terminal can't be searched. */
  find: NonNullable<TerminalView['find']>
  endFind: () => void
  canFind: () => boolean
  atBottom: boolean
  cwd: string
  error: string | null
  focus: () => void
  jumpToLatest: () => void
  restart: () => void
  startFresh: () => void
  forget: () => void
  close: () => Promise<string | null>
  setContainer: (node: HTMLDivElement | null) => void
  status: TerminalStatus
}

const MAX_QUEUED_INPUT_BYTES = 64 * 1024
/** The backend's MAX_INPUT_BYTES: no `shell::pty::write` may carry more. */
const MAX_WRITE_BYTES = 64 * 1024
const HEARTBEAT_MS = 10_000

type XtermModule = typeof import('../../xterm')

let xtermLoad: Promise<XtermModule> | null = null

/**
 * The terminal emulator, imported once on first use: it ships as its own
 * module asset (ui/xterm.ts, kind `module`) so a console tab that never
 * opens a terminal never downloads it. A failed import clears the memo so
 * the next attempt imports again. The memo outlives a hot reload of
 * xterm.js alone: new bytes reach a tab when page.js reloads.
 */
function loadXterm(host: Host): Promise<XtermModule> {
  if (!host.importModule) {
    return Promise.reject(
      new Error('this console predates lazy modules; update the ade worker'),
    )
  }
  xtermLoad ??= host
    .importModule<XtermModule>('ide/xterm.js')
    .catch((error: unknown) => {
      xtermLoad = null
      throw error
    })
  return xtermLoad
}

/**
 * Input typed while a write is in flight goes out together when it lands: one
 * `shell::pty::write` per round trip instead of one per keystroke, in order,
 * none larger than `maxBytes` (a bigger paste goes in pieces). `send` reports
 * its own failures; the writer only carries on with what is left.
 */
export function createTerminalInputWriter(
  send: (data: Uint8Array) => Promise<void>,
  maxBytes = MAX_WRITE_BYTES,
): (data: Uint8Array) => void {
  const pending: Uint8Array[] = []
  let pendingBytes = 0
  let flushing = false
  const flush = async () => {
    flushing = true
    while (pendingBytes > 0) {
      const chunk = new Uint8Array(Math.min(pendingBytes, maxBytes))
      let filled = 0
      while (filled < chunk.length) {
        const head = pending[0]
        const take = Math.min(head.length, chunk.length - filled)
        chunk.set(head.subarray(0, take), filled)
        filled += take
        if (take === head.length) pending.shift()
        else pending[0] = head.subarray(take)
      }
      pendingBytes -= chunk.length
      await send(chunk).catch(() => undefined)
    }
    flushing = false
  }
  return (data) => {
    if (data.byteLength === 0) return
    pending.push(data)
    pendingBytes += data.byteLength
    if (!flushing) void flush()
  }
}

function decodeBase64(value: string): Uint8Array {
  const binary = window.atob(value)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index)
  }
  return bytes
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000))
  }
  return window.btoa(binary)
}

function binaryStringToBytes(value: string): Uint8Array {
  const bytes = new Uint8Array(value.length)
  for (let index = 0; index < value.length; index += 1) {
    bytes[index] = value.charCodeAt(index) & 0xff
  }
  return bytes
}

/**
 * Whether a pane measures large enough to size a terminal from. One mid-layout
 * (docking, splitting, a collapsed sidebar) measures as a sliver, and one in a
 * hidden panel or tab, still mounted, measures nothing at all.
 */
export function terminalPaneMeasurable(container: Element): boolean {
  const rect = container.getBoundingClientRect()
  return rect.width >= 40 && rect.height >= 24
}

function browserLocalStorage(): Storage | null {
  if (typeof window === 'undefined') return null
  try {
    return window.localStorage
  } catch {
    return null
  }
}

function findPaneLease(
  storage: Storage | null,
  storageKey: string,
  paneId: string,
): LocalTerminalLease | null {
  return (
    loadRecoverableTerminalLeases(storage, storageKey).find(
      (lease) => lease.paneId === paneId,
    ) ?? null
  )
}

export async function detachTerminalSessionForUnmount(
  host: Host,
  router: TerminalOutputRouter,
  storageKey: string,
  paneId: string,
  active: UnmountTerminalSession,
): Promise<void> {
  saveRecoverableTerminalLease(null, storageKey, {
    paneId,
    sessionId: active.sessionId,
    reconnectToken: active.reconnectToken,
    lastSequence: active.lastSequence,
  })
  active.unsubscribe()
  router.drain(active.sessionId)
  await host.iii.call('shell::pty::detach', {
    session_id: active.sessionId,
    access_key: active.accessKey,
  })
}

export function useTerminalSession(
  options: TerminalSessionOptions | LegacyTerminalSessionOptions,
): TerminalSession {
  const legacyHost = 'host' in options ? options.host : null
  const ownedRouter = useMemo(
    () => (legacyHost ? createTerminalOutputRouter(legacyHost) : null),
    [legacyHost],
  )
  useEffect(() => () => ownedRouter?.dispose(), [ownedRouter])

  const paneId = 'host' in options ? 'legacy-terminal' : options.paneId
  const root = options.root
  const visible = 'host' in options ? root.length > 0 : options.visible
  const router = 'host' in options ? ownedRouter : options.router
  const leaseStore =
    'host' in options ? browserLocalStorage() : options.leaseStore
  const storageKey =
    'host' in options
      ? legacyTerminalStorageKey(root)
      : (options.storageKey ?? 'iii::shell-ui::terminal-leases')
  const host = router ? terminalOutputRouterHost(router) : legacyHost
  const chatRef = 'host' in options ? undefined : options.chatRef
  const openFileRef = useRef<OpenTerminalFile | undefined>(undefined)
  openFileRef.current = 'host' in options ? undefined : options.openFile
  const [container, setContainer] = useState<HTMLDivElement | null>(null)
  const [state, dispatch] = useReducer(
    reduceTerminalSessionState,
    root,
    createTerminalSessionState,
  )
  // Where this shell was started: paths in its output begin there.
  const cwdRef = useRef(state.cwd)
  cwdRef.current = state.cwd
  const [atBottom, setAtBottom] = useState(true)
  const [restartToken, setRestartToken] = useState(0)
  const [loadError, setLoadError] = useState<string | null>(null)
  const viewRef = useRef<TerminalView | null>(null)
  // The console's shared terminal could not be drawn here: the pane uses its
  // own xterm from then on.
  const [sharedFailed, setSharedFailed] = useState(false)
  const fitRef = useRef<(() => void) | null>(null)
  // The size every terminal in the console shares, agent pages included. Held
  // in a ref for the mount effect below: changing the type must not rebuild a
  // terminal, which would drop the pane's scrollback.
  const [fontSize] = useTerminalFontSize()
  const fontSizeRef = useRef(fontSize)
  fontSizeRef.current = fontSize
  const terminalCleanupRef = useRef<(() => void) | null>(null)
  const activeRef = useRef<ActiveTerminalSession | null>(null)
  const leaseRef = useRef<LocalTerminalLease | null>(null)
  const dimensionsRef = useRef({ cols: 80, rows: 24 })
  const preMountOutputRef = useRef<Uint8Array[]>([])
  const queuedInputRef = useRef<Uint8Array[]>([])
  const queuedInputBytesRef = useRef(0)
  // What this pane's terminal shows: a session, through a sequence, in that
  // terminal instance. A reattach while the instance lives resumes after it
  // instead of clearing the screen and replaying everything the backend kept.
  const shownRef = useRef<{
    view: TerminalView
    sessionId: string
    sequence: number
  } | null>(null)
  const resizeTimerRef = useRef<number | null>(null)
  const gapReplayTimerRef = useRef<number | null>(null)
  const connectionPromiseRef = useRef<Promise<TerminalConnection> | null>(null)
  const localCoordinatorRef = useRef<TerminalConnectionCoordinator | null>(null)
  if (!localCoordinatorRef.current) {
    localCoordinatorRef.current = createTerminalConnectionCoordinator()
  }
  const connectionCoordinator =
    'host' in options
      ? localCoordinatorRef.current
      : (options.connectionCoordinator ?? localCoordinatorRef.current)
  const exitNotifiedRef = useRef(false)
  const liveFramesRef = useRef(new Map<number, TerminalFrame>())
  // While a pane's saved output is replayed into a fresh terminal, the
  // reply-soliciting sequences in it are dropped so the terminal does not answer
  // them a second time and type those answers into the shell. Live output and
  // the person's own keystrokes never pass through the filter.
  const replayingRef = useRef(false)
  const replayCarryRef = useRef<Uint8Array>(NO_BYTES)

  const saveLease = useCallback(
    (lease: LocalTerminalLease) => {
      leaseRef.current = lease
      saveRecoverableTerminalLease(leaseStore, storageKey, lease)
    },
    [leaseStore, storageKey],
  )

  const removeLease = useCallback(() => {
    const reconnectToken = leaseRef.current?.reconnectToken
    leaseRef.current = null
    removeRecoverableTerminalLease(
      leaseStore,
      storageKey,
      paneId,
      reconnectToken,
    )
  }, [leaseStore, paneId, storageKey])

  const appendOutput = useCallback((data: Uint8Array) => {
    let bytes = data
    if (replayingRef.current) {
      const filtered = filterReplayedQueries(replayCarryRef.current, data)
      replayCarryRef.current = filtered.carry
      bytes = filtered.output
      if (bytes.length === 0) return
    } else if (replayCarryRef.current.length > 0) {
      // Replay ended part-way through a sequence: classify it against the first
      // live bytes so a query split across the boundary is not answered either,
      // then the rest of the live output passes through untouched.
      const resolved = resolveReplayCarry(replayCarryRef.current, data)
      replayCarryRef.current = resolved.carry
      bytes = resolved.output
      if (bytes.length === 0) return
    }
    const view = viewRef.current
    if (!view) {
      preMountOutputRef.current.push(bytes)
      return
    }
    view.write(bytes)
  }, [])

  // Close the replay window. Any unfinished sequence stays in replayCarryRef and
  // is resolved against the first live output by appendOutput, so a query split
  // across the boundary is dropped there rather than written back and answered.
  const endReplay = useCallback(() => {
    replayingRef.current = false
  }, [])

  const applyFrame = useCallback(
    (frame: TerminalFrame) => {
      const active = activeRef.current
      if (!active || frame.sequence <= active.lastSequence) return
      try {
        appendOutput(decodeBase64(frame.data))
      } catch (error) {
        dispatch({
          type: 'failed',
          error: `Terminal output decode failed: ${errorMessage(error)}`,
        })
        return
      }
      // The sequence lives in `active` only: nothing renders it, and the
      // lease gets it when the pane unmounts, so a frame re-renders nothing
      // and writes nothing to storage.
      active.lastSequence = frame.sequence
    },
    [appendOutput],
  )

  const scheduleReplay = useCallback(() => {
    if (gapReplayTimerRef.current !== null) return
    gapReplayTimerRef.current = window.setTimeout(() => {
      gapReplayTimerRef.current = null
      setRestartToken((token) => token + 1)
    }, 250)
  }, [])

  const outputGapRef = useRef<OutputGap | null>(null)
  if (!outputGapRef.current) {
    outputGapRef.current = createOutputGap(() =>
      setRestartToken((token) => token + 1),
    )
  }
  const outputGap = outputGapRef.current

  const applyExit = useCallback(
    (exit: {
      exit_code: number | null
      signal: string | null
      error: string | null
    }) => {
      if (!exitNotifiedRef.current) {
        let detail = `exit ${exit.exit_code ?? '?'}`
        if (exit.error) detail = `error: ${exit.error}`
        else if (exit.signal) detail = exit.signal
        appendOutput(new TextEncoder().encode(`\r\n[process ${detail}]\r\n`))
        exitNotifiedRef.current = true
      }
      dispatch({ type: 'exited', error: exit.error })
    },
    [appendOutput],
  )

  const applyOutputEvent = useCallback(
    (event: PtyOutputEvent) => {
      const active = activeRef.current
      if (!active || event.session_id !== active.sessionId) return
      if (event.data) {
        let frames: TerminalFrame[]
        try {
          frames = bufferTerminalFrame(
            liveFramesRef.current,
            { sequence: event.sequence, data: event.data },
            active.lastSequence,
          )
        } catch (error) {
          dispatch({ type: 'failed', error: errorMessage(error) })
          return
        }
        for (const frame of frames) applyFrame(frame)
        outputGap.arrived(
          liveFramesRef.current.size > 0 ? active.lastSequence + 1 : null,
        )
      }
      if (event.eof) {
        applyExit({
          exit_code: event.exit_code,
          signal: event.signal,
          error: event.error,
        })
      }
    },
    [applyExit, applyFrame, outputGap],
  )

  const writeInput = useCallback(
    async (session: ActiveTerminalSession, data: Uint8Array) => {
      if (!host) return
      try {
        await host.iii.call('shell::pty::write', {
          session_id: session.sessionId,
          access_key: session.accessKey,
          data: encodeBase64(data),
        })
      } catch (error) {
        if (
          activeRef.current?.sessionId === session.sessionId &&
          activeRef.current.generation === session.generation
        ) {
          dispatch({ type: 'failed', error: errorMessage(error) })
        }
      }
    },
    [host],
  )

  const sendInput = useCallback(
    (data: Uint8Array) => {
      if (data.byteLength === 0) return
      const active = activeRef.current
      if (active) {
        active.write(data)
        return
      }
      if (
        queuedInputBytesRef.current + data.byteLength >
        MAX_QUEUED_INPUT_BYTES
      ) {
        dispatch({
          type: 'failed',
          error: `Terminal input queue exceeds ${MAX_QUEUED_INPUT_BYTES} bytes`,
        })
        return
      }
      queuedInputRef.current.push(data)
      queuedInputBytesRef.current += data.byteLength
    },
    [],
  )

  const sendResize = useCallback(
    (cols: number, rows: number) => {
      const dimensions = normalizeTerminalDimensions(cols, rows)
      dimensionsRef.current = dimensions
      const active = activeRef.current
      if (!active || !host) return
      if (resizeTimerRef.current !== null) {
        window.clearTimeout(resizeTimerRef.current)
      }
      resizeTimerRef.current = window.setTimeout(() => {
        resizeTimerRef.current = null
        void host.iii
          .call('shell::pty::resize', {
            session_id: active.sessionId,
            access_key: active.accessKey,
            cols: dimensions.cols,
            rows: dimensions.rows,
          })
          .catch((error) => {
            if (
              activeRef.current?.sessionId === active.sessionId &&
              activeRef.current.generation === active.generation
            ) {
              dispatch({ type: 'failed', error: errorMessage(error) })
            }
          })
      }, 60)
    },
    [host],
  )

  useEffect(() => {
    if (!visible || !container || !host) return
    let cancelled = false
    let retryTimer = 0
    // The import can take a while: focus the user has since put elsewhere
    // (the editor, the chat composer) stays there.
    const focusedBefore = document.activeElement

    // A console that has the shared terminal draws this pane with it, and no
    // xterm is loaded. Leases, replay and input below are the same for both.
    const Shared = sharedFailed ? null : sharedTerminalComponent()
    if (Shared) {
      setLoadError(null)
      // It measures itself and reports through `onResize`.
      fitRef.current = null
      const shared = createSharedView({
        Shared,
        container,
        fontSize: fontSizeRef.current,
        onInput: sendInput,
        onResize: (cols, rows) => {
          // Not from a sliver: see `fitTerminal` below.
          if (terminalPaneMeasurable(container)) sendResize(cols, rows)
        },
        onAtBottom: setAtBottom,
        files: terminalFiles(host, () => cwdRef.current, () => openFileRef.current),
        onReady: (view) => {
          viewRef.current = view
          view.setFontSize(fontSizeRef.current)
          for (const chunk of preMountOutputRef.current) view.write(chunk)
          preMountOutputRef.current = []
          if (mayTakeFocus(container, focusedBefore)) view.focus()
        },
        onFailed: () => {
          if (cancelled) return
          // What the shared terminal already took is gone with it: the backend
          // replays it onto the xterm.
          const tookOutput = viewRef.current !== null
          setSharedFailed(true)
          if (tookOutput) setRestartToken((token) => token + 1)
        },
      })
      return () => {
        cancelled = true
        shared.dispose()
        viewRef.current = null
      }
    }

    // A module still registering 404s at first: retry, backing off. A
    // console without importModule never loads it, so that fails once.
    const load = (attempt: number): Promise<XtermModule> =>
      loadXterm(host).catch((error: unknown) => {
        if (cancelled) throw error
        preMountOutputRef.current = []
        setLoadError(`Terminal failed to load: ${errorMessage(error)}`)
        if (!host.importModule) throw error
        return new Promise<XtermModule>((resolve) => {
          retryTimer = window.setTimeout(
            () => resolve(load(attempt + 1)),
            Math.min(30_000, 1_000 * 2 ** attempt),
          )
        })
      })
    void load(0).then(
      ({ Terminal, FitAddon }) => {
        if (cancelled) return
        setLoadError(null)
        const readTheme = () => {
          const styles = window.getComputedStyle(container)
          const color = (name: string, fallback: string) =>
            styles.getPropertyValue(name).trim() || fallback
          const background = color('--color-bg', styles.backgroundColor || '#111111')
          return {
            background,
            foreground: color('--color-ink', styles.color || '#e5e5e5'),
            cursor: color('--color-ink', styles.color || '#e5e5e5'),
            cursorAccent: background,
            selectionBackground: color('--color-surface-active', '#3a3a3a'),
            ...terminalAnsiPalette(background),
          }
        }
        const styles = window.getComputedStyle(container)
        const color = (name: string, fallback: string) =>
          styles.getPropertyValue(name).trim() || fallback
        const terminal = new Terminal({
          cursorBlink: true,
          cursorStyle: 'block',
          fontFamily: color(
            '--font-mono',
            'ui-monospace, SFMono-Regular, Menlo, monospace',
          ),
          fontSize: fontSizeRef.current,
          lineHeight: 1.2,
          scrollback: 10_000,
          scrollOnUserInput: true,
          theme: readTheme(),
        })
        const fitAddon = new FitAddon()
        const terminalHost = document.createElement('div')
        terminalHost.className = 'shui-xterm-host'
        terminal.loadAddon(fitAddon)
        container.appendChild(terminalHost)
        terminal.open(terminalHost)
        terminal.attachCustomKeyEventHandler((event) => !isTerminalPageKey(event))

        const input = terminal.onData((data) =>
          sendInput(new TextEncoder().encode(data)),
        )
        const binary = terminal.onBinary((data) =>
          sendInput(binaryStringToBytes(data)),
        )
        const resized = terminal.onResize(({ cols, rows }) =>
          sendResize(cols, rows),
        )
        const scrolled = terminal.onScroll((viewportY) => {
          setAtBottom(viewportY >= terminal.buffer.active.baseY)
        })
        for (const chunk of preMountOutputRef.current) terminal.write(chunk)
        preMountOutputRef.current = []

        let fitFrame = 0
        const fitTerminal = () => {
          // Fitting a sliver hands the PTY a 1-column terminal, and the shell
          // redraws its prompt at that width — the stray "%" marks and clipped
          // prompts that survive the pane growing back. Inside a hidden panel the
          // fit addon reads the CSS size, "100%", as 100px: a few cells square.
          if (!terminalPaneMeasurable(container)) return
          try {
            fitAddon.fit()
          } catch {
            return
          }
          dimensionsRef.current = normalizeTerminalDimensions(
            terminal.cols,
            terminal.rows,
          )
        }
        const scheduleFit = () => {
          if (fitFrame) window.cancelAnimationFrame(fitFrame)
          fitFrame = window.requestAnimationFrame(() => {
            fitFrame = 0
            fitTerminal()
          })
        }
        fitRef.current = fitTerminal
        const view: TerminalView = {
          write: (data) => {
            const viewport = terminal.buffer.active.viewportY
            const following = viewport >= terminal.buffer.active.baseY
            terminal.write(data, () => {
              if (following) {
                terminal.scrollToBottom()
              } else {
                terminal.scrollToLine(viewport)
              }
            })
          },
          reset: () => terminal.reset(),
          focus: () => terminal.focus(),
          scrollToBottom: () => terminal.scrollToBottom(),
          setFontSize: (size) => {
            terminal.options.fontSize = size
            fitTerminal()
          },
        }
        viewRef.current = view
        const observer = new ResizeObserver(scheduleFit)
        observer.observe(container)
        const themeObserver = new MutationObserver(() => {
          terminal.options.theme = readTheme()
        })
        themeObserver.observe(document.documentElement, {
          attributeFilter: ['data-theme', 'class'],
        })
        const frame = window.requestAnimationFrame(() => {
          fitTerminal()
          if (mayTakeFocus(container, focusedBefore)) terminal.focus()
        })

        terminalCleanupRef.current = () => {
          window.cancelAnimationFrame(frame)
          if (fitFrame) window.cancelAnimationFrame(fitFrame)
          themeObserver.disconnect()
          observer.disconnect()
          scrolled.dispose()
          resized.dispose()
          binary.dispose()
          input.dispose()
          terminal.dispose()
          if (viewRef.current === view) viewRef.current = null
          if (fitRef.current === fitTerminal) fitRef.current = null
        }
      },
      () => undefined,
    )
    return () => {
      cancelled = true
      window.clearTimeout(retryTimer)
      terminalCleanupRef.current?.()
      terminalCleanupRef.current = null
    }
  }, [container, host, sendInput, sendResize, sharedFailed, visible])

  // New type means new cell metrics: the pane refits, and the PTY learns the
  // new geometry through the onResize path the session already forwards. A
  // pane too small to fit (a hidden one) keeps its size until the
  // ResizeObserver refits it.
  useEffect(() => {
    viewRef.current?.setFontSize(fontSize)
  }, [fontSize])

  useEffect(() => {
    void restartToken
    // No shell behind a terminal that failed to load: it detaches until a
    // retry mounts one, and its output stays with the backend meanwhile.
    if (!visible || !router || !host || !root || loadError) return
    // Closing, the pane only waits to be removed: no attach, and above all no
    // fresh shell when the attach finds the old one gone.
    if (connectionCoordinator.closing) return
    let cancelled = false
    const attempt = connectionCoordinator.begin()
    const { generation } = attempt
    const { cols, rows } = dimensionsRef.current
    const lease = findPaneLease(leaseStore, storageKey, paneId)
    leaseRef.current = lease
    // The terminal still shows this session up to a sequence (a transport
    // reconnect, a sequence gap, a retried attach): attach after it and keep
    // the screen. Anything else starts again from a clean screen.
    const shown = shownRef.current
    const resumeAfter =
      lease &&
      shown &&
      shown.sessionId === lease.sessionId &&
      shown.view === viewRef.current
        ? shown.sequence
        : 0
    preMountOutputRef.current = []
    queuedInputRef.current = []
    queuedInputBytesRef.current = 0
    activeRef.current = null
    liveFramesRef.current.clear()
    if (resumeAfter === 0) {
      exitNotifiedRef.current = false
      dispatch({ type: 'connecting', cwd: root })
      viewRef.current?.reset()
    }

    const connectionPromise = connectTerminalSession({
      host,
      router,
      root,
      lease,
      requestId: attempt.requestId,
      cols,
      rows,
      afterSequence: resumeAfter,
      conversationId: chatRef?.current,
    })
    connectionPromiseRef.current = connectionPromise
    void connectionPromise
      .then(async (connection) => {
        let credentialsPersisted = false
        try {
          if (cancelled || !connectionCoordinator.isCurrent(generation)) {
            try {
              saveLease({
                paneId,
                sessionId: connection.sessionId,
                reconnectToken: connection.reconnectToken,
                lastSequence: lease?.lastSequence ?? 0,
              })
            } catch {
              await closeTerminalConnection(host, router, connection)
              removeLease()
              return
            }
            if (cancelled && connectionCoordinator.isCurrent(generation)) {
              await disposeTerminalConnection(host, router, connection)
            } else {
              connection.unsubscribe()
            }
            return
          }
          const nextLease = reduceTerminalLease(lease, {
            type: 'restarted',
            lease: {
              paneId,
              sessionId: connection.sessionId,
              reconnectToken: connection.reconnectToken,
              lastSequence: resumeAfter,
            },
          })
          if (!nextLease) {
            throw new Error('terminal connection did not produce a lease')
          }
          saveLease(nextLease)
          credentialsPersisted = true
          if (cancelled) {
            await disposeTerminalConnection(host, router, connection)
            return
          }

          const active: ActiveTerminalSession = {
            generation,
            sessionId: connection.sessionId,
            accessKey: connection.accessKey,
            reconnectToken: connection.reconnectToken,
            lastSequence: nextLease.lastSequence,
            unsubscribe: connection.unsubscribe,
            write: createTerminalInputWriter((data) =>
              writeInput(active, data),
            ),
          }
          activeRef.current = active
          dispatch({
            type: 'connected',
            sessionId: connection.sessionId,
            cwd: connection.cwd,
          })
          const activated = connection.activate(applyOutputEvent)
          if (connection.truncated) {
            // Output after the resume point is gone, so what the backend kept
            // no longer continues the screen: it starts over from that.
            if (resumeAfter > 0) {
              exitNotifiedRef.current = false
              viewRef.current?.reset()
            }
            dispatch({ type: 'replay-truncated' })
            appendOutput(new TextEncoder().encode(REPLAY_TRUNCATION_NOTICE))
          }
          if (activated.requiresReplay) {
            scheduleReplay()
          } else {
            for (const frame of activated.frames) {
              if (frame.sequence <= activated.replayThrough) {
                // Replay: filter out the queries so they are not answered again.
                replayingRef.current = true
                applyFrame(frame)
                continue
              }
              // Past the replay point the output is live again and must answer.
              endReplay()
              const contiguous = bufferTerminalFrame(
                liveFramesRef.current,
                frame,
                active.lastSequence,
              )
              for (const pendingFrame of contiguous) applyFrame(pendingFrame)
            }
            endReplay()
            outputGap.arrived(
              liveFramesRef.current.size > 0 ? active.lastSequence + 1 : null,
            )
          }
          for (const event of activated.events) applyOutputEvent(event)

          const exited = exitedStatus(connection.status)
          if (exited) {
            applyExit(exited)
          } else if (connection.status === 'detached') {
            dispatch({
              type: 'disconnected',
              error: 'terminal session detached during attach',
            })
          }
          connectionCoordinator.complete(generation)

          const queuedInput = queuedInputRef.current
          queuedInputRef.current = []
          queuedInputBytesRef.current = 0
          for (const data of queuedInput) active.write(data)
          // A fresh shell may have a command waiting for it; the pty holds
          // the keystrokes until the shell reads them.
          const startup = lease ? null : takeTerminalStartupCommand(paneId)
          if (startup) active.write(new TextEncoder().encode(`${startup}\r`))
          const latest = dimensionsRef.current
          if (latest.cols !== cols || latest.rows !== rows) {
            sendResize(latest.cols, latest.rows)
          }
        } catch (error) {
          if (
            activeRef.current?.sessionId === connection.sessionId &&
            activeRef.current.generation === generation
          ) {
            activeRef.current = null
          }
          try {
            if (credentialsPersisted) {
              await disposeTerminalConnection(host, router, connection)
            } else {
              await closeTerminalConnection(host, router, connection)
              removeLease()
            }
          } catch (cleanupError) {
            throw new Error(
              `${errorMessage(error)}; terminal cleanup failed: ${errorMessage(cleanupError)}`,
            )
          }
          throw error
        }
      })
      .catch((error) => {
        if (cancelled || connectionCoordinator.closing) return
        if (lease && backendConfirmedSessionMissing(error)) {
          removeLease()
          setRestartToken((token) => token + 1)
          return
        }
        if (
          lease &&
          !terminalTakenElsewhere(error) &&
          !terminalOpenElsewhere(error)
        ) {
          dispatch({
            type: 'reconnecting',
            error: errorMessage(error),
          })
          scheduleReplay()
          return
        }
        dispatch({
          type: lease ? 'disconnected' : 'failed',
          error: errorMessage(error),
        })
      })
      .finally(() => {
        if (connectionPromiseRef.current === connectionPromise) {
          connectionPromiseRef.current = null
        }
      })

    return () => {
      cancelled = true
      const active = activeRef.current
      activeRef.current = null
      outputGap.clear()
      queuedInputRef.current = []
      queuedInputBytesRef.current = 0
      if (!active) return
      if (viewRef.current) {
        shownRef.current = {
          view: viewRef.current,
          sessionId: active.sessionId,
          sequence: active.lastSequence,
        }
      }
      void detachTerminalSessionForUnmount(
        host,
        router,
        storageKey,
        paneId,
        active,
      ).catch(() => undefined)
    }
  }, [
    appendOutput,
    applyExit,
    applyFrame,
    applyOutputEvent,
    chatRef,
    connectionCoordinator,
    endReplay,
    host,
    leaseStore,
    loadError,
    outputGap,
    paneId,
    removeLease,
    restartToken,
    root,
    router,
    saveLease,
    scheduleReplay,
    sendResize,
    storageKey,
    visible,
    writeInput,
  ])

  useEffect(() => {
    if (!visible || !host) return
    let interrupted = false
    let retryScheduled = false
    return host.iii.addConnectionStateListener((connectionState) => {
      if (connectionState === 'connected') {
        if (interrupted && !retryScheduled) {
          interrupted = false
          retryScheduled = true
          connectionCoordinator.invalidate()
          setRestartToken((token) => token + 1)
          retryScheduled = false
        }
        return
      }
      interrupted = true
      if (activeRef.current || connectionPromiseRef.current) {
        dispatch({
          type: 'reconnecting',
          error: 'Terminal transport disconnected; reconnecting',
        })
      }
    })
  }, [connectionCoordinator, host, visible])

  // A window that closes unmounts nothing. Letting go here is what lets the
  // chat's terminals come back at once in another browser; without it the
  // worker waits a minute, in case the page returns. A reload attaches again
  // by its lease.
  useEffect(() => {
    if (!visible || !host || !chatRef) return
    const letGo = () => {
      const active = activeRef.current
      if (!active || !chatRef.current) return
      void host.iii
        .call('shell::pty::detach', {
          session_id: active.sessionId,
          access_key: active.accessKey,
        })
        .catch(() => undefined)
    }
    // The browser kept the page and shows it again as it was.
    const takeUp = (event: PageTransitionEvent) => {
      if (event.persisted) setRestartToken((token) => token + 1)
    }
    window.addEventListener('pagehide', letGo)
    window.addEventListener('pageshow', takeUp)
    return () => {
      window.removeEventListener('pagehide', letGo)
      window.removeEventListener('pageshow', takeUp)
    }
  }, [chatRef, host, visible])

  useEffect(() => {
    if (!visible || !host || !container) return
    const heartbeat = window.setInterval(() => {
      const active = activeRef.current
      // A backgrounded page, or a pane in a hidden panel or tab, has nothing
      // to keep in step; the next beat after it shows again does.
      if (
        !active ||
        document.visibilityState === 'hidden' ||
        !terminalPaneMeasurable(container)
      ) {
        return
      }
      const { cols, rows } = dimensionsRef.current
      void host.iii
        .call('shell::pty::resize', {
          session_id: active.sessionId,
          access_key: active.accessKey,
          cols,
          rows,
        })
        .catch((error) => {
          if (
            activeRef.current?.sessionId === active.sessionId &&
            activeRef.current.generation === active.generation
          ) {
            dispatch({ type: 'failed', error: errorMessage(error) })
          }
        })
    }, HEARTBEAT_MS)
    return () => window.clearInterval(heartbeat)
  }, [container, host, visible])

  useEffect(
    () => () => {
      if (resizeTimerRef.current !== null) {
        window.clearTimeout(resizeTimerRef.current)
      }
      if (gapReplayTimerRef.current !== null) {
        window.clearTimeout(gapReplayTimerRef.current)
      }
    },
    [],
  )

  const close = useCallback(async () => {
    connectionCoordinator.closing = true
    if (connectionPromiseRef.current) {
      try {
        await connectionPromiseRef.current
      } catch {
        connectionPromiseRef.current = null
      }
    }
    const active = activeRef.current
    let refused = false
    if (active && host) {
      try {
        await host.iii.call('shell::pty::close', {
          session_id: active.sessionId,
          access_key: active.accessKey,
        })
      } catch (error) {
        refused = terminalCredentialsRefused(error)
        if (!backendConfirmedSessionMissing(error)) {
          connectionCoordinator.closing = false
          dispatch({ type: 'failed', error: errorMessage(error) })
          throw error
        }
      }
      active.unsubscribe()
      router?.drain(active.sessionId)
      activeRef.current = null
    }
    // Refused is not closed: another window may have the terminal, and the
    // lease finds out below.
    if (active && host && !refused) {
      let warning: string | null = null
      try {
        removeLease()
      } catch (error) {
        warning = errorMessage(error)
      }
      dispatch({ type: 'closed' })
      return warning
    }

    const lease =
      leaseRef.current ?? findPaneLease(leaseStore, storageKey, paneId)
    if (lease && host && router) {
      try {
        const warning = await reclaimTerminalLease(
          host,
          router,
          { ...lease, update: saveLease, remove: removeLease },
          { byHand: true },
        )
        dispatch({ type: 'closed' })
        return warning
      } catch (error) {
        connectionCoordinator.closing = false
        dispatch({ type: 'failed', error: errorMessage(error) })
        throw error
      }
    }
    try {
      removeLease()
    } catch (error) {
      dispatch({ type: 'closed' })
      return errorMessage(error)
    }
    dispatch({ type: 'closed' })
    return null
  }, [
    connectionCoordinator,
    host,
    leaseStore,
    paneId,
    removeLease,
    router,
    saveLease,
    storageKey,
  ])

  const restart = useCallback(() => {
    void close()
      .then(() => {
        connectionCoordinator.closing = false
        viewRef.current?.reset()
        preMountOutputRef.current = []
        setRestartToken((token) => token + 1)
      })
      .catch(() => undefined)
  }, [close, connectionCoordinator])

  const forget = useCallback(() => {
    const active = activeRef.current
    activeRef.current = null
    if (active) {
      active.unsubscribe()
      router?.drain(active.sessionId)
      if (host) {
        void host.iii
          .call('shell::pty::detach', {
            session_id: active.sessionId,
            access_key: active.accessKey,
          })
          .catch(() => undefined)
      }
    }
    liveFramesRef.current.clear()
    removeLease()
    dispatch({ type: 'closed' })
  }, [host, removeLease, router])

  const startFresh = useCallback(() => {
    forget()
    connectionCoordinator.closing = false
    viewRef.current?.reset()
    preMountOutputRef.current = []
    setRestartToken((token) => token + 1)
  }, [connectionCoordinator, forget])

  const focus = useCallback(() => viewRef.current?.focus(), [])
  const find = useCallback<TerminalSession['find']>((query, step) => viewRef.current?.find?.(query, step) ?? null, [])
  const endFind = useCallback(() => viewRef.current?.endFind?.(), [])
  const canFind = useCallback(() => viewRef.current?.canFind?.() ?? false, [])
  const jumpToLatest = useCallback(() => {
    viewRef.current?.scrollToBottom()
    viewRef.current?.focus()
    setAtBottom(true)
  }, [])

  // One object per change, not per render: panes register it and memoized
  // slots pass it down, so a fresh one each render would redo both.
  return useMemo(
    () => ({
      atBottom,
      find,
      endFind,
      canFind,
      cwd: state.cwd,
      error: loadError ?? state.error,
      focus,
      jumpToLatest,
      restart,
      startFresh,
      forget,
      close,
      setContainer,
      status: state.status,
    }),
    [
      atBottom,
      find,
      endFind,
      canFind,
      close,
      focus,
      forget,
      jumpToLatest,
      loadError,
      restart,
      startFresh,
      state.cwd,
      state.error,
      state.status,
    ],
  )
}
