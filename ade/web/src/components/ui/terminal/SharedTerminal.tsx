import {
  type CSSProperties,
  type Ref,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from 'react'
import {
  bindingMatchesEvent,
  shortcutPlatform,
} from '@/lib/keybindings/bindings'
import { resolveBindings } from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'
import type { PageShortcut } from '@/types/injectable-ui'
import type { TerminalBackend } from './backend'
import { isConsoleShortcut } from './console-keys'
import { createFileLinks, type TerminalFiles } from './file-links'
import {
  createFinder,
  type TerminalFindResult,
  type TerminalFindStep,
} from './finder'
import { isTerminalUrl } from './src/links'
import type { GhosttyAssetLoader } from './src/runtime'
import { GhosttyTerminalSurface, type TouchMark } from './src/surface'
import { TouchCopy } from './TouchCopy'
import { TouchKeys } from './TouchKeys'
import { readTerminalTheme } from './theme'
import {
  type TerminalKey,
  type TouchKey,
  type TouchModifier,
  withModifier,
} from './touch-keys'
import { browserZoomFactor } from './zoom'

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
 * label, so only http and https pass. The engine and the xterm fallback are
 * gated by this same function. A file goes another way (`file-links.ts`): to the
 * page, which shows it, and never to the browser.
 */
function openableLink(text: string): string | null {
  if (!isTerminalUrl(text)) return null
  try {
    const { protocol, href } = new URL(text)
    return protocol === 'http:' || protocol === 'https:' ? href : null
  } catch {
    // Not `URL.canParse`: Safari has it from 17 on.
    return null
  }
}

function binaryStringToBytes(data: string): Uint8Array {
  return Uint8Array.from(data, (unit) => unit.charCodeAt(0))
}

const TEXT_FIELD = 'input, textarea, [contenteditable="true"]'

/** Not for a sliver: the scrollback would be wrapped at a few columns and lose
    its oldest lines, for a size that is gone again in a moment. A hidden
    terminal (no size at all) has to hear of it, to stop drawing. */
function observeResize(element: Element, callback: () => void): () => void {
  const observer = new ResizeObserver(() => {
    const { width, height } = element.getBoundingClientRect()
    if (width === 0 || height === 0 || (width >= 40 && height >= 24)) callback()
  })
  observer.observe(element)
  return () => observer.disconnect()
}

const held = (modifier: TouchModifier) =>
  modifier === 'ctrl' ? { ctrlKey: true } : { altKey: true }

/** A key that types one character, not one of a composition. */
const isCharacterKey = (event: KeyboardEvent) =>
  [...event.key].length === 1 &&
  !event.isComposing &&
  event.keyCode !== 229 &&
  !event.ctrlKey &&
  !event.altKey &&
  !event.metaKey

/** What the engine is drawing, while it does: it answers a query right then. */
type Drawing = 'live' | 'replayed' | null

/** The Ghostty surface, as the backend the component drives. */
function ghosttyBackend(
  surface: GhosttyTerminalSurface,
  draws: (what: Drawing) => void,
): TerminalBackend {
  const finder = createFinder(surface)
  return {
    find: finder.find,
    endFind: finder.end,
    write: (text, replayed = false) => {
      draws(replayed ? 'replayed' : 'live')
      try {
        surface.write(text)
      } finally {
        draws(null)
      }
    },
    paste: (text) => void surface.pasteFromClipboard(async () => text),
    setGrid: (grid) => surface.setSharedGrid(grid),
    focus: () => surface.focus(),
    press: (key) => surface.pressKey(new KeyboardEvent('keydown', key)),
    commit: () => surface.commitComposition(),
    setTheme: (theme) => surface.setTheme(theme),
    setFont: (font) => {
      void surface.setFont(font)
    },
    reset: () => surface.resetAndWrite(''),
    scrollToBottom: () => surface.scrollToBottom(),
    isAtBottom: () => surface.isAtBottom(),
    getSelection: () => surface.getSelection(),
    clearSelection: () => surface.clearSelection(),
    dispose: () => surface.dispose(),
  }
}

export interface SharedTerminalHandle {
  /** Output for the screen. Kept until a backend has loaded. `replayed`: the
      program wrote it earlier, so the queries in it get no answer now. */
  write(data: Uint8Array | string, options?: { replayed?: boolean }): void
  /**
   * The size the PTY really has, which can lag behind `onResize` or be
   * smaller when somebody else shares it. The terminal draws that grid, never
   * more than fits. Without a call it draws all that fits.
   */
  resize(cols: number, rows: number): void
  focus(): void
  /** Text as if pasted. False while there is no backend to take it. */
  paste(text: string): boolean
  /** Sends a key as the program wants it now, after the word that an on-screen
      keyboard still holds back. */
  press(key: TerminalKey): void
  /** Clears the screen and scrollback, for a replay that starts over. */
  reset(): void
  scrollToBottom(): void
  /** Whether the viewport sits at the newest output (true before a backend). */
  isAtBottom(): boolean
  /** The text the user has marked, as plain text; '' without a mark. */
  getSelection(): string
  /**
   * Shows a match of `query` in the scrollback and the screen, and marks it. Null
   * where it can't search: before the engine is there, and in the xterm fallback.
   */
  find(query: string, step: TerminalFindStep): TerminalFindResult | null
  /** Ends the search: the match is no longer marked. */
  endFind(): void
  /** Whether `find` can search now. */
  canFind(): boolean
  /** Ends the terminal for good; unmounting does the same. */
  dispose(): void
  /**
   * Bytes for the PTY: what the user types or pastes, and the terminal's own
   * answers to the program's queries. Returns the unsubscribe function.
   */
  onData(listener: (data: Uint8Array) => void): () => void
  /**
   * The viewport may have moved: the user scrolled, or `scrollToBottom` ran.
   * The listener reads `isAtBottom()`; nothing is polled. Returns the
   * unsubscribe function.
   */
  onScroll(listener: () => void): () => void
  /** The mark has changed or is gone: read it with `getSelection()`. Returns
      the unsubscribe function. */
  onSelectionChange(listener: () => void): () => void
}

interface SharedTerminalProps {
  ref?: Ref<SharedTerminalHandle>
  /** The grid that fits, once it has settled: resize the PTY to it. */
  onResize?: (cols: number, rows: number) => void
  /** The engine did not start (no WebAssembly, a failed download): a note for
      the caller. The terminal falls back to xterm on its own, so this is not a
      reason to hide it. */
  onError?: (error: unknown) => void
  /**
   * The page's own shortcuts that work from inside the terminal, such as the one
   * that hides it. The terminal leaves them to the page. Besides these it keeps
   * copy, select all and paging through the scrollback for itself; the rest goes
   * to the program.
   */
  pageShortcuts?: readonly PageShortcut[]
  /** The terminal's own answers to the program's queries go here, and not to
      `onData`: they are nothing somebody typed. `asked` is false for one that
      no output asked for just now: a report of a new size, to a program that
      wants to hear of each. */
  onReply?: (data: Uint8Array, asked: boolean) => void
  /** A click on a web link goes here, with its address, and opens nothing. */
  onLink?: (href: string) => void
  /** Nothing is typed any more, and every key is the page's. */
  readOnly?: boolean
  /** False leaves out the keys beside a phone's keyboard. */
  touchKeys?: boolean
  /** File paths in the output open too, by this. Set it from the start. */
  files?: TerminalFiles
  fontSize?: number
  /** Dark in a light console too, for a command that paints for a dark terminal. */
  dark?: boolean
  /** Layout. The colours are the terminal's own. */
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
  pageShortcuts,
  onReply,
  onLink,
  readOnly = false,
  touchKeys = true,
  files,
  fontSize,
  dark = false,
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
  const selectionListenersRef = useRef(new Set<() => void>())
  // Ctrl or Alt from the keys beside a phone's keyboard, for what comes next.
  const [modifier, setModifier] = useState<TouchModifier | null>(null)
  const modifierRef = useRef(modifier)
  const arm = useCallback((next: TouchModifier | null) => {
    modifierRef.current = next
    setModifier(next)
  }, [])
  // What was asked for before a backend was there.
  const pendingRef = useRef({
    output: [] as { text: string; replayed: boolean }[],
    grid: null as { cols: number; rows: number } | null,
    // Where the focus was when it was asked for; undefined for not asked.
    focusFrom: undefined as Element | null | undefined,
  })
  const giveUpRef = useRef<((error: unknown) => void) | null>(null)
  // A character can be split over two writes.
  const decoderRef = useRef<TextDecoder | null>(null)
  // What a finger has marked, until the mark changes or is gone.
  const markRef = useRef<TouchMark | null>(null)
  const [mark, setMark] = useState<TouchMark | null>(null)
  const showMark = useCallback((next: TouchMark | null) => {
    if (markRef.current === next) return
    markRef.current = next
    setMark(next)
  }, [])

  const latest = {
    onResize,
    onError,
    pageShortcuts,
    onReply,
    onLink,
    readOnly,
    fontSize,
    files,
  }
  const latestRef = useRef(latest)
  useEffect(() => {
    latestRef.current = latest
  })

  useImperativeHandle(
    ref,
    () => ({
      write(data, { replayed = false } = {}) {
        if (disposedRef.current) return
        decoderRef.current ??= new TextDecoder()
        const text =
          typeof data === 'string'
            ? data
            : decoderRef.current.decode(data, { stream: true })
        const backend = backendRef.current
        if (!backend) {
          pendingRef.current.output.push({ text, replayed })
          return
        }
        try {
          backend.write(text, replayed)
          // Output can take the marked lines away, and the engine tells nobody.
          if (markRef.current && !backend.getSelection()) {
            backend.clearSelection?.()
            showMark(null)
          }
        } catch (error) {
          giveUpRef.current?.(error)
        }
      },
      resize(cols, rows) {
        pendingRef.current.grid = { cols, rows }
        backendRef.current?.setGrid({ cols, rows })
      },
      focus() {
        if (backendRef.current) backendRef.current.focus()
        else pendingRef.current.focusFrom = document.activeElement
      },
      paste(text) {
        const backend = backendRef.current
        backend?.commit()
        backend?.paste(text)
        return backend !== null
      },
      press(key) {
        backendRef.current?.commit()
        backendRef.current?.press(key)
      },
      reset() {
        // What starts over begins with a whole character.
        decoderRef.current = null
        // No backend yet: nothing is on screen, so drop what was kept for it.
        const backend = backendRef.current
        if (!backend) {
          pendingRef.current.output = []
          return
        }
        try {
          backend.reset()
          showMark(null)
        } catch (error) {
          giveUpRef.current?.(error)
        }
      },
      scrollToBottom() {
        backendRef.current?.scrollToBottom()
      },
      isAtBottom() {
        try {
          return backendRef.current?.isAtBottom() ?? true
        } catch (error) {
          giveUpRef.current?.(error)
          return true
        }
      },
      getSelection() {
        return backendRef.current?.getSelection() ?? ''
      },
      find(query, step) {
        try {
          return backendRef.current?.find?.(query, step) ?? null
        } catch (error) {
          giveUpRef.current?.(error)
          return null
        }
      },
      canFind() {
        return backendRef.current?.find !== undefined
      },
      endFind() {
        try {
          backendRef.current?.endFind?.()
        } catch (error) {
          giveUpRef.current?.(error)
        }
      },
      dispose() {
        disposedRef.current = true
        pendingRef.current.output = []
        showMark(null)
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
      onSelectionChange(listener) {
        selectionListenersRef.current.add(listener)
        return () => selectionListenersRef.current.delete(listener)
      },
    }),
    [showMark],
  )

  useEffect(() => {
    const mount = mountRef.current
    if (!mount || disposedRef.current) return
    // Its own element per run: a start that was overtaken clears only its own.
    const host = document.createElement('div')
    host.className = 'relative min-h-0 w-full flex-1 overflow-hidden'
    mount.append(host)
    let ended = false

    const send = (data: Uint8Array) => {
      if (ended) return
      for (const listener of listenersRef.current) listener(data)
    }
    const sendText = (data: string) => send(new TextEncoder().encode(data))
    const sendBinary = (data: string) => {
      if (!latestRef.current.readOnly) send(binaryStringToBytes(data))
    }
    let drawing: Drawing = null
    const sendReply = (data: string, asked = drawing === 'live') => {
      if (drawing === 'replayed' || ended) return
      const { onReply } = latestRef.current
      if (onReply) onReply(new TextEncoder().encode(data), asked)
      else sendText(data)
    }
    const fireScroll = () => {
      if (ended) return
      for (const listener of scrollListenersRef.current) listener()
    }
    const fireSelection = () => {
      if (ended) return
      showMark(null)
      for (const listener of selectionListenersRef.current) listener()
    }

    const teardown = () => {
      if (ended) return
      ended = true
      const backend = backendRef.current
      backendRef.current = null
      host.remove()
      try {
        backend?.dispose()
      } catch {
        // An engine that has broken may break again while it is taken down.
      }
    }
    teardownRef.current = teardown

    // Hand a backend the output, size and focus kept before it existed. What
    // was kept stays until all of it is drawn: the fallback may need it.
    const adopt = (next: TerminalBackend) => {
      const pending = pendingRef.current
      next.setGrid(pending.grid)
      for (const { text, replayed } of pending.output)
        next.write(text, replayed)
      pending.output = []
      backendRef.current = next
      // Starting can take seconds: whoever writes somewhere else by now (in the
      // chat's composer) goes on writing there.
      const { activeElement } = document
      if (
        pending.focusFrom !== undefined &&
        (!activeElement ||
          activeElement === pending.focusFrom ||
          !activeElement.matches(TEXT_FIELD) ||
          // The body, or the pane the console has just handed the keyboard to.
          activeElement.contains(mount))
      )
        next.focus()
      pending.focusFrom = undefined
      setBackend(next)
    }

    const giveUp = (error: unknown) => {
      if (ended) return
      teardown()
      disposedRef.current = true
      pendingRef.current.output = []
      setFailure({ error })
    }
    giveUpRef.current = giveUp

    // The armed Ctrl or Alt is for one typed character, and gone with whatever is
    // typed next.
    const modified = (data: string) => {
      const modifier = modifierRef.current
      if (!modifier) return data
      arm(null)
      return withModifier(data, modifier)
    }

    // Typing or pasting shows what was typed, as in xterm. What the terminal says
    // on its own moves nothing: its answers to a program (`onReply`), and that it
    // got or lost the focus, which a click to mark old output causes too.
    const sendInput = (data: string) => {
      if (latestRef.current.readOnly) return
      const backend = backendRef.current
      const typed = data !== '\x1b[I' && data !== '\x1b[O'
      try {
        if (typed && backend && !backend.isAtBottom()) backend.scrollToBottom()
      } catch (error) {
        giveUp(error)
        return
      }
      sendText(typed ? modified(data) : data)
    }
    const isPageShortcut = (event: KeyboardEvent) => {
      if (latestRef.current.readOnly) return true
      const platform = shortcutPlatform()
      if (isConsoleShortcut(event, platform)) return true
      return (latestRef.current.pageShortcuts ?? []).some((shortcut) =>
        (typeof shortcut === 'string'
          ? [shortcut]
          : resolveBindings(shortcut, platform)
        ).some((binding) => bindingMatchesEvent(binding, event, platform)),
      )
    }

    const openLink = (text: string) => {
      const href = openableLink(text)
      if (!href) return
      const { onLink } = latestRef.current
      if (onLink) onLink(href)
      else window.open(href, '_blank', 'noopener,noreferrer')
    }

    let surface: GhosttyTerminalSurface | null = null
    const fileLinks = createFileLinks(
      () => latestRef.current.files,
      () => surface?.refreshLinkActivation(),
    )

    GhosttyTerminalSurface.create(host, {
      loadAsset,
      theme: readTerminalTheme(mount),
      font: {
        family: getComputedStyle(mount).fontFamily,
        size: latestRef.current.fontSize,
      },
      host: { windowZoomFactor: browserZoomFactor, observeResize },
      onData: sendInput,
      onReply: (data) => sendReply(data),
      onBinary: sendBinary,
      onResize: (cols, rows) => {
        if (!ended) latestRef.current.onResize?.(cols, rows)
      },
      onScroll: fireScroll,
      onSelectionChange: fireSelection,
      onTouchMark: (next) => {
        if (!ended) showMark(next)
      },
      beforeKey: (event) => {
        if (isPageShortcut(event)) {
          arm(null)
          return false
        }
        // Where an on-screen keyboard reports real keys, the engine encodes them
        // together with the armed one, as the program asked for.
        const modifier = modifierRef.current
        if (!modifier || !isCharacterKey(event)) return true
        event.preventDefault()
        event.stopPropagation()
        arm(null)
        surface?.pressKey(
          new KeyboardEvent('keydown', {
            // The keyboard begins with a capital; Ctrl means the letter.
            key: modifier === 'ctrl' ? event.key.toLowerCase() : event.key,
            code: event.code,
            ...held(modifier),
          }),
        )
        return false
      },
      // The surface calls `onLinkActivate` only when a click or tap ends on the
      // link it began on; hovering and output never do. Both are checked, so
      // that a link that may not open does not look like one either.
      // A path becomes one once the page has said that the file is there, which
      // is asked for the one under the pointer only.
      canActivateLink: (text) =>
        openableLink(text) !== null || fileLinks.isKnown(text),
      ...(latestRef.current.files && {
        validateLink: fileLinks.check,
        onLinkHover: (text: string | null, ...others: string[]) =>
          void fileLinks.hover(text === null ? [] : [text, ...others]),
      }),
      onLinkActivate: (text) =>
        openableLink(text) === null ? fileLinks.open(text) : openLink(text),
    })
      .then((created) => {
        if (ended) {
          created.dispose()
          return
        }
        surface = created
        try {
          adopt(
            ghosttyBackend(created, (next) => {
              drawing = next
            }),
          )
        } catch (error) {
          created.dispose()
          throw error
        }
      })
      .catch((error: unknown) => {
        if (ended) return
        // The engine's canvas fills the element; xterm would open below it.
        host.replaceChildren()
        latestRef.current.onError?.(error)
        // A separate chunk, so xterm never rides along when the engine works.
        void import('./xterm-fallback').then(({ createXtermFallback }) => {
          if (ended) return
          let fallback: TerminalBackend
          try {
            fallback = createXtermFallback(host, {
              isPageShortcut,
              theme: readTerminalTheme(mount),
              font: {
                family: getComputedStyle(mount).fontFamily,
                size: latestRef.current.fontSize,
              },
              onData: (data) => {
                if (latestRef.current.readOnly) return
                sendText([...data].length === 1 ? modified(data) : data)
              },
              // xterm says nothing on its own.
              onReply: (data) => sendReply(data, true),
              onBinary: sendBinary,
              onResize: (cols, rows) => {
                if (!ended) latestRef.current.onResize?.(cols, rows)
              },
              onScroll: fireScroll,
              onSelectionChange: fireSelection,
              canOpenLink: (text) => openableLink(text) !== null,
              openLink,
            })
          } catch (fallbackError) {
            giveUp(fallbackError)
            return
          }
          adopt(fallback)
        }, giveUp)
      })
    return teardown
  }, [arm, showMark])

  const pressTouchKey = (key: TouchKey) => {
    const backend = backendRef.current
    // First what was typed before it: some keyboards hold back a whole word.
    backend?.commit()
    // Which can have used the armed one.
    const modifier = modifierRef.current
    if ('modifier' in key) {
      arm(modifier === key.modifier ? null : key.modifier)
      return
    }
    arm(null)
    backend?.press({ ...key.press, ...(modifier && held(modifier)) })
  }
  const disarm = useCallback(() => arm(null), [arm])

  // biome-ignore lint/correctness/useExhaustiveDependencies: `dark` and the class decide the colours read from the element; the observer catches theme changes.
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
  }, [backend, dark, className])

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
      data-terminal=""
      style={SCROLLBAR}
      className={cn(
        'relative flex size-full min-h-0 flex-col overflow-hidden font-mono',
        // `readTerminalTheme` reads the background and the text off the element.
        // The page's own, so that it follows the app theme, or dark in each: then
        // the mark too, which is drawn in a token that a light console has light.
        dark
          ? 'bg-terminal text-terminal-ink [--color-surface-active:color-mix(in_srgb,var(--color-terminal-ink)_25%,var(--color-terminal))]'
          : 'bg-bg text-ink',
        className,
      )}
    >
      {mark ? (
        <TouchCopy
          mark={mark}
          onCopied={() => backendRef.current?.clearSelection?.()}
        />
      ) : null}
      {touchKeys && !readOnly ? (
        <TouchKeys
          terminal={mountRef}
          modifier={modifier}
          onKey={pressTouchKey}
          onHide={disarm}
        />
      ) : null}
    </div>
  )
}
