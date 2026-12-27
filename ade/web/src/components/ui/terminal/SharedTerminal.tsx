import {
  type CSSProperties,
  type Ref,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from 'react'
import { cn } from '@/lib/utils'
import type { TerminalBackend } from './backend'
import { isTerminalUrl } from './src/links'
import type { GhosttyAssetLoader } from './src/runtime'
import { GhosttyTerminalSurface } from './src/surface'
import { readTerminalTheme } from './theme'

/* Vite only sees an asset when its path is written out in `new URL`. */
const ENGINE_URLS: Record<Parameters<GhosttyAssetLoader>[0], URL> = {
  'ghostty-vt.wasm': new URL('./vendor/ghostty-vt.wasm', import.meta.url),
  'ghostty-write-pty.wasm': new URL(
    './vendor/ghostty-write-pty.wasm',
    import.meta.url,
  ),
}

/** Fetches a part of the engine. A failed response throws: its body is an
    error page, which would fail later as broken WebAssembly. */
const loadAsset: GhosttyAssetLoader = async (name) => {
  const response = await fetch(ENGINE_URLS[name])
  if (!response.ok) {
    throw new Error(`Unable to load ${name} (${response.status})`)
  }
  return response.arrayBuffer()
}

/**
 * The address a terminal link may open, or null. The text comes from whatever
 * runs in the terminal, and an OSC 8 link can carry any scheme behind any
 * label, so only http and https pass. T3 is looser: its surface hands every
 * link to the app, which also opens files and `file:` addresses. The engine and
 * the xterm fallback are gated by this same function.
 */
function openableLink(text: string): string | null {
  if (!isTerminalUrl(text) || !URL.canParse(text)) return null
  const { protocol, href } = new URL(text)
  return protocol === 'http:' || protocol === 'https:' ? href : null
}

function binaryStringToBytes(data: string): Uint8Array {
  return Uint8Array.from(data, (unit) => unit.charCodeAt(0))
}

/** The Ghostty surface, as the backend the component drives. */
function ghosttyBackend(surface: GhosttyTerminalSurface): TerminalBackend {
  return {
    write: (text) => surface.write(text),
    setGrid: (grid) => surface.setSharedGrid(grid),
    focus: () => surface.focus(),
    setTheme: (theme) => surface.setTheme(theme),
    setFont: (font) => {
      void surface.setFont(font)
    },
    reset: () => surface.resetAndWrite(''),
    scrollToBottom: () => surface.scrollToBottom(),
    isAtBottom: () => surface.isAtBottom(),
    dispose: () => surface.dispose(),
  }
}

export interface SharedTerminalHandle {
  /** Output for the screen. Kept until a backend has loaded. */
  write(data: Uint8Array | string): void
  /**
   * The size the PTY really has, which can lag behind `onResize` or be
   * smaller when somebody else shares it. The terminal draws that grid, never
   * more than fits. Without a call it draws all that fits.
   */
  resize(cols: number, rows: number): void
  focus(): void
  /** Clears the screen and scrollback, for a replay that starts over. */
  reset(): void
  scrollToBottom(): void
  /** Whether the viewport sits at the newest output (true before a backend). */
  isAtBottom(): boolean
  /** Ends the terminal for good; unmounting does the same. */
  dispose(): void
  /**
   * Bytes for the PTY: what the user types or pastes, and the terminal's own
   * answers to the program's queries. Returns the unsubscribe function.
   */
  onData(listener: (data: Uint8Array) => void): () => void
  /**
   * The viewport moved from the user's own scrolling (wheel, touch, keyboard,
   * scrollbar). The listener reads `isAtBottom()`; nothing is polled. Returns
   * the unsubscribe function.
   */
  onScroll(listener: () => void): () => void
}

interface SharedTerminalProps {
  ref?: Ref<SharedTerminalHandle>
  /** The grid that fits, once it has settled: resize the PTY to it. */
  onResize?: (cols: number, rows: number) => void
  /** The engine did not start (no WebAssembly, a failed download): a note for
      the caller. The terminal falls back to xterm on its own, so this is not a
      reason to hide it. */
  onError?: (error: unknown) => void
  fontSize?: number
  /** Layout, or another background and text colour: the terminal paints with
      this element's own. */
  className?: string
}

/** What the surface's scrollbar is drawn with: a grey that shows on a dark and
    on a light terminal. */
const SCROLLBAR = {
  '--app-scrollbar-width': '6px',
  '--app-scrollbar-thumb': 'var(--color-ink-faint)',
  '--app-scrollbar-thumb-hover': 'var(--color-ink-faint)',
} as CSSProperties

/**
 * The one terminal of the console and the worker pages: the Ghostty engine
 * where its WebAssembly starts, an xterm fallback where it can't. It fills its
 * parent.
 *
 * Load it with `import('@/components/ui/terminal')` when a terminal is first
 * shown, never statically from a module that is always loaded: it brings the
 * engine with it. The WebAssembly itself is fetched on the first mount, and the
 * xterm fallback is a separate chunk fetched only if the engine fails.
 *
 * Where neither starts it throws while rendering, for an error boundary.
 *
 * The clipboard is never read, in either backend (T3's engine reads it on the
 * paste shortcut, and the xterm fallback loads no clipboard addon) nor for a
 * program that asks with OSC 52. Copying a selection and the browser's own
 * paste event are the user's actions.
 */
export function SharedTerminal({
  ref,
  onResize,
  onError,
  fontSize,
  className,
}: SharedTerminalProps) {
  const mountRef = useRef<HTMLDivElement>(null)
  const [backend, setBackend] = useState<TerminalBackend | null>(null)
  const [failure, setFailure] = useState<{ error: unknown } | null>(null)
  const backendRef = useRef<TerminalBackend | null>(null)
  const teardownRef = useRef<(() => void) | null>(null)
  const disposedRef = useRef(false)
  const listenersRef = useRef(new Set<(data: Uint8Array) => void>())
  const scrollListenersRef = useRef(new Set<() => void>())
  // What was asked for before a backend was there.
  const pendingRef = useRef({
    output: [] as string[],
    grid: null as { cols: number; rows: number } | null,
    focus: false,
  })
  // A character can be split over two writes.
  const decoderRef = useRef<TextDecoder | null>(null)

  const latestRef = useRef({ onResize, onError, fontSize })
  useEffect(() => {
    latestRef.current = { onResize, onError, fontSize }
  })

  useImperativeHandle(
    ref,
    () => ({
      write(data) {
        if (disposedRef.current) return
        decoderRef.current ??= new TextDecoder()
        const text =
          typeof data === 'string'
            ? data
            : decoderRef.current.decode(data, { stream: true })
        if (backendRef.current) backendRef.current.write(text)
        else pendingRef.current.output.push(text)
      },
      resize(cols, rows) {
        pendingRef.current.grid = { cols, rows }
        backendRef.current?.setGrid({ cols, rows })
      },
      focus() {
        if (backendRef.current) backendRef.current.focus()
        else pendingRef.current.focus = true
      },
      reset() {
        // No backend yet: nothing is on screen, so drop what was kept for it.
        if (backendRef.current) backendRef.current.reset()
        else pendingRef.current.output = []
      },
      scrollToBottom() {
        backendRef.current?.scrollToBottom()
      },
      isAtBottom() {
        return backendRef.current?.isAtBottom() ?? true
      },
      dispose() {
        disposedRef.current = true
        pendingRef.current.output = []
        listenersRef.current.clear()
        teardownRef.current?.()
      },
      onData(listener) {
        listenersRef.current.add(listener)
        return () => listenersRef.current.delete(listener)
      },
      onScroll(listener) {
        scrollListenersRef.current.add(listener)
        return () => scrollListenersRef.current.delete(listener)
      },
    }),
    [],
  )

  useEffect(() => {
    const mount = mountRef.current
    if (!mount || disposedRef.current) return
    // Its own element per run: a start that was overtaken clears only its own.
    const host = document.createElement('div')
    host.className = 'relative size-full'
    mount.append(host)
    let ended = false

    const send = (data: Uint8Array) => {
      if (ended) return
      for (const listener of listenersRef.current) listener(data)
    }
    const sendText = (data: string) => send(new TextEncoder().encode(data))
    const sendBinary = (data: string) => send(binaryStringToBytes(data))
    const fireScroll = () => {
      if (ended) return
      for (const listener of scrollListenersRef.current) listener()
    }

    const teardown = () => {
      if (ended) return
      ended = true
      backendRef.current?.dispose()
      backendRef.current = null
      host.remove()
    }
    teardownRef.current = teardown

    // Hand a backend the output, size and focus kept before it existed.
    const adopt = (next: TerminalBackend) => {
      backendRef.current = next
      const pending = pendingRef.current
      next.setGrid(pending.grid)
      for (const text of pending.output.splice(0)) next.write(text)
      if (pending.focus) next.focus()
      pending.focus = false
      setBackend(next)
    }

    const giveUp = (error: unknown) => {
      if (ended) return
      teardown()
      disposedRef.current = true
      pendingRef.current.output = []
      setFailure({ error })
    }

    const openLink = (text: string) => {
      const href = openableLink(text)
      if (href) window.open(href, '_blank', 'noopener,noreferrer')
    }

    GhosttyTerminalSurface.create(host, {
      loadAsset,
      theme: readTerminalTheme(mount),
      font: {
        family: getComputedStyle(mount).fontFamily,
        size: latestRef.current.fontSize,
      },
      onData: sendText,
      onReply: sendText,
      onBinary: sendBinary,
      onResize: (cols, rows) => {
        if (!ended) latestRef.current.onResize?.(cols, rows)
      },
      onScroll: fireScroll,
      onSelectionChange: () => {},
      beforeKey: () => true,
      // The surface calls `onLinkActivate` only when a click or tap ends on the
      // link it began on; hovering and output never do. Both are checked, so
      // that a link that may not open does not look like one either.
      canActivateLink: (text) => openableLink(text) !== null,
      onLinkActivate: (text) => openLink(text),
    }).then(
      (created) => {
        if (ended) {
          created.dispose()
          return
        }
        adopt(ghosttyBackend(created))
      },
      (error: unknown) => {
        if (ended) return
        latestRef.current.onError?.(error)
        // A separate chunk, so xterm never rides along when the engine works.
        void import('./xterm-fallback').then(({ createXtermFallback }) => {
          if (ended) return
          let fallback: TerminalBackend
          try {
            fallback = createXtermFallback(host, {
              theme: readTerminalTheme(mount),
              font: {
                family: getComputedStyle(mount).fontFamily,
                size: latestRef.current.fontSize,
              },
              onData: sendText,
              onBinary: sendBinary,
              onResize: (cols, rows) => {
                if (!ended) latestRef.current.onResize?.(cols, rows)
              },
              onScroll: fireScroll,
              canOpenLink: (text) => openableLink(text) !== null,
              openLink,
            })
          } catch (fallbackError) {
            giveUp(fallbackError)
            return
          }
          adopt(fallback)
        }, giveUp)
      },
    )
    return teardown
  }, [])

  // biome-ignore lint/correctness/useExhaustiveDependencies: the class decides the colours read from the element; the observer catches theme changes.
  useEffect(() => {
    const mount = mountRef.current
    if (!mount || !backend) return
    const apply = () => backend.setTheme(readTerminalTheme(mount))
    // On the class and on the first backend, and on every theme change — which
    // `use-theme` makes by re-stamping `data-theme` even between two dark themes
    // (Grove → Ocean), so a value watch on light/dark alone would miss it.
    apply()
    const observer = new MutationObserver(apply)
    observer.observe(document.documentElement, {
      attributeFilter: ['data-theme', 'class'],
    })
    return () => observer.disconnect()
  }, [backend, className])

  useEffect(() => {
    if (!mountRef.current) return
    const family = getComputedStyle(mountRef.current).fontFamily
    backend?.setFont({ family, size: fontSize })
  }, [backend, fontSize])

  // Neither engine started: the caller's error boundary takes over.
  if (failure) throw failure.error

  return (
    <div
      ref={mountRef}
      style={SCROLLBAR}
      className={cn(
        // The page's own background and text, so the terminal follows the app
        // theme (`readTerminalTheme` reads these off the element); a caller
        // that wants another terminal colour overrides with `className`.
        'size-full min-h-0 overflow-hidden bg-bg font-mono text-ink',
        className,
      )}
    />
  )
}
