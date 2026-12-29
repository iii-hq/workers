/**
 * One tab's workspace, under the tab strip: the toolbar (back / forward /
 * reload, the address bar, the annotate and menu buttons), the
 * screencast-fed viewport filling the rest of the pane, and — only when
 * asked for from the ⋮ menu — the developer tools docked below it
 * (console | network | downloads | history).
 *
 * Selecting a tab starts its screencast, which wakes a sleeping tab: the
 * viewport shows "opening the page" until the first frame lands. The
 * viewport tracks the pane's size through browser::resize so the frame
 * fills it and clicks map 1:1; the device toolbar pins a size instead.
 *
 * The page remounts this component per tab (React key), so all state here —
 * url draft, annotate mode, type buffer, devtools pane — is tab-local.
 */

import {
  Badge,
  Button,
  ConfirmDialog,
  type Host,
  IconButton,
  Input,
  SegmentedControl,
  StatusPanel,
  Toolbar,
} from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { usePaneState } from '@iii-dev/console-ui/hooks'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ArrowLeft,
  ArrowRight,
  ExternalLink,
  FileText,
  Globe,
  HatGlasses,
  Info,
  Lock,
  MessageSquarePlus,
  RotateCw,
  Search,
  TriangleAlert,
  X,
} from '@iii-workers/icons'
import type { RefObject } from 'react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  BROWSER_ON_NAVIGATED_FUNCTION_ID,
  BROWSER_ON_PICKED_FUNCTION_ID,
  type BrowserClickOptions,
  type BrowserCookie,
  type BrowserFindAction,
  type BrowserSessionInfo,
  clearBrowserData,
  clickBrowserAt,
  controlBrowserHistory,
  downloadFile,
  errorMessage,
  fileFromBase64,
  findInBrowserPage,
  elementLabel,
  hintBrowserPick,
  listBrowserCookies,
  navigateBrowser,
  parseCookieFile,
  parsePickedEvent,
  pinLabel,
  pressBrowserKey,
  printBrowserPageToPdf,
  resizeBrowser,
  resolveBrowserPick,
  screenshotFileName,
  scrollBrowserAt,
  setBrowserCookies,
  takeBrowserScreenshot,
  typeBrowserText,
  zoomBrowserPage,
} from '../lib/browser'
import { displayUrl, siteSecurity, toUrlOrSearch } from '../lib/address'
import { cn } from '../lib/cn'
import {
  type CookieFileSites,
  cookieSites,
  loadedSentence,
} from '../lib/cookie-sites'
import { useBrowserSessionEvent } from '../lib/events'
import type { WaitingHandoff } from '../lib/handoffs'
import {
  type Annotation,
  type AnnotationSet,
  type AnnotationTool,
  addAnnotation,
  addElementMark,
  addShape,
  annotationFileName,
  annotationPinFileName,
  annotationsMarkdown,
  labelAnnotation,
  MIN_SHAPE_SIZE,
  moveAnnotation,
  noteAnnotation,
  removeAnnotation,
  renderAnnotatedImage,
  renderAnnotationCrop,
  resizeAnnotation,
  undoAnnotation,
} from './annotations'
import { saveAnnotationSet } from './annotations-store'
import { ConsolePanel } from './ConsolePanel'
import { CookieFileDialog } from './CookieFileDialog'
import {
  type DevicePreset,
  type DeviceState,
  DeviceToolbar,
} from './DeviceToolbar'
import { DoctorDialog } from './DoctorDialog'
import { DownloadsPanel, useDownloadCount } from './DownloadsPanel'
import { FindBar, type FindState } from './FindBar'
import { HandoffBar } from './HandoffBar'
import { HistoryPanel } from './HistoryPanel'
import { NetworkPanel } from './NetworkPanel'
import { PageMenu } from './PageMenu'
import { type LiveFrame, useLiveFrames } from './useLiveFrames'
import { useLiveStream } from './useLiveStream'
import { Viewport } from './Viewport'

const PICKED_FN = 'iii::browser-ui::picked'
const TOOL_HINTS: Record<AnnotationTool, string> = {
  pin: 'Click a spot to drop a numbered pin.',
  select: 'Click an element to box it, labelled with its selector.',
  rect: 'Drag a rectangle, then add a note to it.',
  arrow: 'Drag from tail to head, then add a note to it.',
}
/* One glyph tone per shape, read from the console's palette so annotations
   wear the same identity tints as the rest of the ADE; the hexes are the
   fallbacks for a canvas drawn before the tokens resolve. */
const SHAPE_TONES = [
  ['--color-glyph-rose', '#e11d48'],
  ['--color-glyph-amber', '#b7791f'],
  ['--color-glyph-green', '#15803d'],
  ['--color-glyph-blue', '#2563eb'],
  ['--color-glyph-purple', '#7c3aed'],
] as const
const SHAPE_COLORS = SHAPE_TONES.map(([token, fallback]) => {
  if (typeof getComputedStyle !== 'function') return fallback
  const value = getComputedStyle(document.documentElement)
    .getPropertyValue(token)
    .trim()
  return value === '' ? fallback : value
})
const NAVIGATED_FN = 'iii::browser-ui::navigated'
const FIND_DEBOUNCE_MS = 150
const TYPE_FLUSH_MS = 200

type DevtoolsPane = 'console' | 'network' | 'downloads' | 'history'

/** Verbs the page's commands reach through a ref, since they close over
 * this component's tab-local state. */
export interface SessionActions {
  focusUrl: () => void
  toggleAnnotate: () => void
  annotating: () => boolean
  annotationCount: () => number
  sendAnnotations: () => void
  downloadAnnotations: () => void
  clearAnnotations: () => void
  findInPage: () => void
  zoom: (action: 'in' | 'out' | 'reset') => void
  takeScreenshot: () => void
  screenshotToChat: () => void
  printToPdf: () => void
  clearSiteData: () => void
  toggleDevtools: () => void
  showDownloads: () => void
  toggleDeviceToolbar: () => void
  importCookies: () => void
  copyCookies: () => void
  showDiagnostics: () => void
  saveSet: () => void
  openSavedSets: () => void
}

const DEVTOOLS_PANES: readonly DevtoolsPane[] = [
  'console',
  'network',
  'downloads',
  'history',
]
const PANE_LABELS: Record<DevtoolsPane, string> = {
  console: 'Console',
  network: 'Network',
  downloads: 'Downloads',
  history: 'History',
}

interface SessionViewProps {
  /** Opens the saved-sets dialog (page-level; works without a tab). */
  onOpenSavedSets?: (key?: string | null) => void
  /** Opens the dialog that copies sign-ins from another browser; absent when
   * the worker has no profiles to copy them into. */
  onCopySignIns?: () => void
  host: Host
  session: BrowserSessionInfo
  /** What waits for a person, over all tabs. */
  waiting: readonly WaitingHandoff[]
  enabled: boolean
  /** Stable workspace-tab id — namespaces persisted UI state. */
  tabId: string
  /** Populated with this tab's verbs while mounted, so the page's commands
   * can reach them. */
  actionsRef?: RefObject<SessionActions | null>
  onSessionsRefresh: () => void
  onNewTab: (incognito: boolean) => void
  /** A load this pane started began or ended (the tab strip's spinner). */
  onLoadingChange?: (sessionId: string, loading: boolean) => void
}

export function SessionView({
  host,
  onOpenSavedSets,
  onCopySignIns,
  session,
  waiting,
  enabled,
  tabId,
  actionsRef,
  onSessionsRefresh,
  onNewTab,
  onLoadingChange,
}: SessionViewProps) {
  const sessionId = session.session_id
  const asleep = session.active === false
  const handoffs = useMemo(
    () => waiting.filter((h) => h.session_id === sessionId),
    [waiting, sessionId],
  )

  // Developer tools: hidden until asked for, then remembered per workspace
  // tab (open or not, and which pane) so a reload lands where it was left.
  const [devtoolsOpenStored, setDevtoolsOpen] = usePaneState(
    `browser-ui:${tabId || 'page'}:devtools`,
    false,
  )
  const devtoolsOpen = devtoolsOpenStored === true
  const [storedPane, setDevtoolsPane] = usePaneState<DevtoolsPane>(
    `browser-ui:${tabId || 'page'}:dock`,
    'console',
  )
  const devtoolsPane = DEVTOOLS_PANES.includes(storedPane)
    ? storedPane
    : 'console'
  const toggleDevtools = useCallback(
    () => setDevtoolsOpen(!devtoolsOpen),
    [devtoolsOpen, setDevtoolsOpen],
  )
  // A browser's download bubble: the downloads pane, opened on the file.
  const showDownloads = useCallback(() => {
    setDevtoolsPane('downloads')
    setDevtoolsOpen(true)
  }, [setDevtoolsPane, setDevtoolsOpen])

  const [reseedToken, setReseedToken] = useState(0)
  // Bumped when the tab wakes under us, so the screencast is started again
  // on the new page (see useLiveFrames).
  const [wakeToken, setWakeToken] = useState(0)
  // The WebRTC live view when the worker offers it (live_view: webrtc).
  // The screencast runs until its frames are on screen (the first paint,
  // and the fallback if it fails), then stands down.
  const stream = useLiveStream(
    host,
    sessionId,
    enabled && !asleep && session.incognito !== true,
    wakeToken,
  )
  const live = useLiveFrames(
    host,
    sessionId,
    enabled && !stream.live,
    reseedToken,
    wakeToken,
  )
  const streamRef = useRef(stream)
  streamRef.current = stream

  const [actionError, setActionError] = useState<string | null>(null)
  // What an action did, where nothing else on the page shows it.
  const [actionDone, setActionDone] = useState<{
    text: string
    whole: boolean
  } | null>(null)
  const runAction = useCallback(async (action: () => Promise<void>) => {
    try {
      await action()
      setActionError(null)
    } catch (err) {
      setActionError(errorMessage(err))
    }
  }, [])

  // Loads started here (address bar, back/forward/reload): the progress
  // line under the toolbar and the tab's spinner. Counted, so overlapping
  // loads end only when the last one does.
  const [loads, setLoads] = useState(0)
  const loading = loads > 0
  const onLoadingChangeRef = useRef(onLoadingChange)
  onLoadingChangeRef.current = onLoadingChange
  useEffect(() => {
    onLoadingChangeRef.current?.(sessionId, loading)
  }, [sessionId, loading])
  useEffect(() => () => onLoadingChangeRef.current?.(sessionId, false), [sessionId])
  const runLoad = useCallback(
    async (action: () => Promise<void>) => {
      setLoads((n) => n + 1)
      try {
        await runAction(action)
      } finally {
        setLoads((n) => Math.max(0, n - 1))
      }
    },
    [runAction],
  )

  // URL bar: mirrors the tab's committed url, but never clobbers
  // in-progress typing (focus-aware sync). about:blank reads as empty, the
  // way a new tab's bar does.
  const shownUrl = session.url === 'about:blank' ? '' : session.url
  const [urlDraft, setUrlDraft] = useState(shownUrl)
  const urlFocusedRef = useRef(false)
  // Mirrors urlFocusedRef for rendering: unfocused, the bar shows the url
  // the way Chrome does (no scheme, host in full ink, the rest dimmed).
  const [urlFocused, setUrlFocused] = useState(false)
  // The address just submitted: the bar keeps showing it while the load is
  // in flight, like a browser, until the tab's committed url replaces it.
  const pendingUrlRef = useRef<string | null>(null)
  const lastSessionUrlRef = useRef(shownUrl)
  useEffect(() => {
    if (lastSessionUrlRef.current === shownUrl) return
    lastSessionUrlRef.current = shownUrl
    pendingUrlRef.current = null
    if (!urlFocusedRef.current) setUrlDraft(shownUrl)
  }, [shownUrl])

  const submitUrl = useCallback(() => {
    const url = toUrlOrSearch(urlDraft)
    if (!url) return
    setUrlDraft(url)
    pendingUrlRef.current = url
    void runLoad(async () => {
      const result = await navigateBrowser(host.iii, sessionId, url)
      onSessionsRefresh()
      if (result?.download) {
        // The url was a file: the tab stayed on its page, so the bar goes
        // back to that page and the file shows in the downloads pane.
        pendingUrlRef.current = null
        if (!urlFocusedRef.current) setUrlDraft(lastSessionUrlRef.current)
        showDownloads()
        if (result.error) throw new Error(`download blocked: ${result.error}`)
        return
      }
      // Like a browser: the tab shows Chromium's error page; say why here.
      if (result?.error) throw new Error(`page failed to load: ${result.error}`)
    })
    urlInputRef.current?.blur()
  }, [host, urlDraft, sessionId, runLoad, onSessionsRefresh, showDownloads])

  const handleHistory = useCallback(
    (action: 'back' | 'forward' | 'reload') => {
      void runLoad(async () => {
        const result = await controlBrowserHistory(host.iii, sessionId, action)
        if (result?.url && result.url !== 'about:blank') setUrlDraft(result.url)
        onSessionsRefresh()
      })
    },
    [host, sessionId, runLoad, onSessionsRefresh],
  )

  const openCurrentPage = useCallback(() => {
    const url = toUrlOrSearch(urlDraft) || shownUrl
    if (url) window.open(url, '_blank', 'noopener,noreferrer')
  }, [shownUrl, urlDraft])

  // Annotate mode freezes the frame the pins sit on; the live view resumes
  // when the mode ends. The pins outlive the mode until sent or cleared.
  const [annotating, setAnnotating] = useState(false)
  const [tool, setTool] = useState<AnnotationTool>('pin')
  const [drawColor, setDrawColor] = useState<string>(SHAPE_COLORS[0])
  const [frozen, setFrozen] = useState<LiveFrame | null>(null)
  const [annotations, setAnnotations] = useState<Annotation[]>([])
  const [selectedAnnotation, setSelectedAnnotation] = useState<string | null>(
    null,
  )
  const [sending, setSending] = useState(false)
  const unlabeledPinsRef = useRef<string[]>([])
  const liveFrameRef = useRef(live.frame)
  liveFrameRef.current = live.frame
  const annotatingRef = useRef(annotating)
  annotatingRef.current = annotating
  const annotationsRef = useRef(annotations)
  annotationsRef.current = annotations
  const frozenRef = useRef(frozen)
  frozenRef.current = frozen
  const toggleAnnotate = useCallback(() => {
    setAnnotating((current) => {
      if (current) return false
      // Re-entering with unsent marks resumes them on their own frozen
      // frame; only a fresh set starts from the live frame.
      if (annotationsRef.current.length > 0 && frozenRef.current) return true
      const shown = streamRef.current
      const frame =
        (shown.live ? shown.stream?.snapshot() : null) ?? liveFrameRef.current
      if (!frame) {
        setActionError('no frame to annotate yet')
        return false
      }
      setFrozen(frame)
      setAnnotations([])
      setSelectedAnnotation(null)
      unlabeledPinsRef.current = []
      return true
    })
  }, [])
  const annotationSet = useCallback((): AnnotationSet | null => {
    if (!frozen) return null
    return {
      subject: session.url,
      imageUrl: frozen.dataUrl,
      width: frozen.width,
      height: frozen.height,
      annotations,
      capturedAt: Date.now(),
    }
  }, [frozen, session.url, annotations])
  const sendAnnotations = useCallback(() => {
    const set = annotationSet()
    if (!set || set.annotations.length === 0 || !host.chat?.compose) return
    setSending(true)
    void runAction(async () => {
      const whole = new File(
        [await renderAnnotatedImage(set)],
        annotationFileName(set, 'png'),
        { type: 'image/png' },
      )
      const pins = await Promise.all(
        set.annotations.map(async (pin, index) => {
          const blob = await renderAnnotationCrop(set, pin.id)
          return new File([blob], annotationPinFileName(pin, index, 'png'), {
            type: 'image/png',
          })
        }),
      )
      host.chat?.compose?.({
        text: annotationsMarkdown(set),
        files: [whole, ...pins],
      })
      setAnnotating(false)
      setAnnotations([])
      unlabeledPinsRef.current = []
    }).finally(() => setSending(false))
  }, [annotationSet, host, runAction])
  const [saving, setSaving] = useState(false)
  const saveSet = useCallback(() => {
    const set = annotationSet()
    if (!set || set.annotations.length === 0 || saving) return
    setSaving(true)
    void (async () => {
      try {
        await saveAnnotationSet(host.iii, set)
        setActionError(
          `saved ${set.annotations.length} mark${set.annotations.length === 1 ? '' : 's'}`,
        )
      } catch (err) {
        setActionError(errorMessage(err))
      } finally {
        setSaving(false)
      }
    })()
  }, [annotationSet, host, saving])

  const downloadAnnotations = useCallback(() => {
    const set = annotationSet()
    if (!set || set.annotations.length === 0) return
    void runAction(async () => {
      const blob = await renderAnnotatedImage(set)
      downloadFile(
        new File([blob], annotationFileName(set, 'png'), { type: 'image/png' }),
      )
    })
  }, [annotationSet, runAction])
  const clearAnnotations = useCallback(() => {
    setAnnotations([])
    setSelectedAnnotation(null)
    unlabeledPinsRef.current = []
  }, [])
  const drawingIdRef = useRef<string | null>(null)
  const viewportAnnotation = annotating
    ? {
        tool,
        drawColor,
        onAddShape: (kind: 'rect' | 'arrow', x: number, y: number) => {
          if (kind !== 'rect' && kind !== 'arrow') return
          const next = addShape(annotationsRef.current, kind, x, y, drawColor)
          const shape = next[next.length - 1]
          drawingIdRef.current = shape?.id ?? null
          setAnnotations(next)
        },
        onResizeShape: (x2: number, y2: number) => {
          const id = drawingIdRef.current
          if (id) setAnnotations((list) => resizeAnnotation(list, id, x2, y2))
        },
        onEndShape: () => {
          const id = drawingIdRef.current
          drawingIdRef.current = null
          if (!id) return
          const shape = annotationsRef.current.find((a) => a.id === id)
          if (!shape) return
          const w = Math.abs((shape.x2 ?? shape.x) - shape.x)
          const h = Math.abs((shape.y2 ?? shape.y) - shape.y)
          if (w < MIN_SHAPE_SIZE && h < MIN_SHAPE_SIZE) {
            setAnnotations((list) => list.filter((a) => a.id !== id))
            return
          }
          // A finished box or arrow opens its note editor, like a dropped
          // pin, so a mark and its message are one gesture.
          setSelectedAnnotation(id)
        },
        annotations,
        selectedId: selectedAnnotation,
        onAdd: (x: number, y: number) => {
          if (!frozen) return
          if (tool === 'select') {
            // The element under the click becomes a box snapped to its
            // bounds, labelled with its selector - the inspector gesture.
            void hintBrowserPick(
              host.iii,
              sessionId,
              Math.min(frozen.width - 1, Math.round(x * frozen.width)),
              Math.min(frozen.height - 1, Math.round(y * frozen.height)),
            )
              .then((hint) => {
                if (!hint?.hit || !hint.bounds) return
                const b = hint.bounds
                setAnnotations(
                  addElementMark(
                    annotationsRef.current,
                    b.x / frozen.width,
                    b.y / frozen.height,
                    (b.x + b.width) / frozen.width,
                    (b.y + b.height) / frozen.height,
                    drawColor,
                    elementLabel(hint.tag, hint.id, hint.classes),
                  ),
                )
              })
              .catch(() => {})
            return
          }
          const next = addAnnotation(annotationsRef.current, x, y)
          const pin = next[next.length - 1]
          setAnnotations(next)
          if (!pin) return
          unlabeledPinsRef.current.push(pin.id)
          void resolveBrowserPick(
            host.iii,
            sessionId,
            Math.min(frozen.width - 1, Math.round(x * frozen.width)),
            Math.min(frozen.height - 1, Math.round(y * frozen.height)),
          ).catch(() => {
            unlabeledPinsRef.current = unlabeledPinsRef.current.filter(
              (queued) => queued !== pin.id,
            )
          })
        },
        onSelect: setSelectedAnnotation,
        onMove: (id: string, x: number, y: number) =>
          setAnnotations((list) => moveAnnotation(list, id, x, y)),
        onRemove: (id: string) =>
          setAnnotations((list) => removeAnnotation(list, id)),
        onNote: (id: string, note: string) =>
          setAnnotations((list) => noteAnnotation(list, id, note)),
      }
    : null

  useEffect(() => {
    if (!annotating) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      const target = e.target as HTMLElement | null
      // A note field keeps its own Escape; the mode ends from the viewport.
      if (target?.tagName === 'INPUT') return
      e.preventDefault()
      setAnnotating(false)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [annotating])

  // A dropped pin asks the worker what sits under it (the page is still
  // live under the frozen frame); the answer labels the newest unlabeled
  // pin so the note carries the element it points at. Picked events carry
  // no correlation token, so pins waiting for their element label queue up
  // first-in first-out; two quick drops each get their own answer.
  useBrowserSessionEvent({
    host,
    enabled: enabled && annotating,
    functionId: BROWSER_ON_PICKED_FUNCTION_ID,
    sessionId,
    fnId: PICKED_FN,
    onEvent: (payload) => {
      const evt = parsePickedEvent(payload)
      if (!evt || evt.session_id !== sessionId) return
      const id = unlabeledPinsRef.current.shift()
      if (!id) return
      setAnnotations((list) => labelAnnotation(list, id, pinLabel(evt)))
    },
  })

  const handleClickAt = useCallback(
    (x: number, y: number, options?: BrowserClickOptions) => {
      void runAction(() => clickBrowserAt(host.iii, sessionId, x, y, options))
    },
    [host, sessionId, runAction],
  )

  const handleScrollAt = useCallback(
    (x: number, y: number, deltaY: number) => {
      void runAction(() => scrollBrowserAt(host.iii, sessionId, x, y, deltaY))
    },
    [host, sessionId, runAction],
  )

  // Printable characters batch into one type act per idle window; a special
  // key flushes the pending text first so the page sees keystrokes in order.
  const typeBufferRef = useRef('')
  const typeTimerRef = useRef<number | undefined>(undefined)
  const takeTypeBuffer = useCallback(() => {
    window.clearTimeout(typeTimerRef.current)
    typeTimerRef.current = undefined
    const text = typeBufferRef.current
    typeBufferRef.current = ''
    return text
  }, [])

  const flushTypeBuffer = useCallback(() => {
    const text = takeTypeBuffer()
    if (!text) return
    void runAction(() => typeBrowserText(host.iii, sessionId, text))
  }, [host, takeTypeBuffer, sessionId, runAction])

  const handleTextInput = useCallback(
    (text: string) => {
      typeBufferRef.current += text
      window.clearTimeout(typeTimerRef.current)
      typeTimerRef.current = window.setTimeout(flushTypeBuffer, TYPE_FLUSH_MS)
    },
    [flushTypeBuffer],
  )

  const handlePressKey = useCallback(
    (key: string) => {
      const text = takeTypeBuffer()
      void runAction(async () => {
        if (text) await typeBrowserText(host.iii, sessionId, text)
        await pressBrowserKey(host.iii, sessionId, key)
      })
    },
    [host, takeTypeBuffer, sessionId, runAction],
  )

  // Flush any buffered text before the component unmounts, so keystrokes
  // typed against one tab are sent to that tab rather than dropped.
  useEffect(() => {
    return () => {
      flushTypeBuffer()
    }
  }, [flushTypeBuffer])

  const requestHint = useCallback(
    (x: number, y: number) => hintBrowserPick(host.iii, sessionId, x, y),
    [host, sessionId],
  )

  // Match the Chromium viewport to the pane as it resizes, so the streamed
  // frame fills the surface with no letterboxing and clicks map 1:1. The
  // observer fires often; debounce and skip sub-pixel-ish changes. The
  // screencast is CSS-pixel sized whatever the device scale factor, so the
  // pane fit asks for 1x and spares the page a 2x render it cannot show.
  const resizeTimerRef = useRef<number | undefined>(undefined)
  const lastSentSizeRef = useRef<{ w: number; h: number } | null>(null)
  const lastPaneSizeRef = useRef<{ w: number; h: number } | null>(null)
  // A pinned device size takes the viewport out of pane-tracking until reset.
  const [device, setDevice] = useState<DeviceState | null>(null)
  const [showDevice, setShowDevice] = useState(false)
  const deviceRef = useRef(device)
  deviceRef.current = device
  const applyViewport = useCallback(
    (
      width: number,
      height: number,
      dpr?: number,
      mobile?: boolean,
      fit?: boolean,
    ) => {
      void resizeBrowser(host.iii, sessionId, width, height, {
        deviceScaleFactor: dpr,
        mobile,
        fit,
      })
        .then((applied) => {
          if (!applied) return
          setReseedToken((t) => t + 1)
          // The worker clamps (200..4000); a pinned device shows the size
          // that actually applies, not the raw typed number.
          setDevice((current) =>
            current &&
            (current.width !== applied.width ||
              current.height !== applied.height)
              ? { ...current, width: applied.width, height: applied.height }
              : current,
          )
        })
        .catch(() => {})
    },
    [host, sessionId],
  )
  // Over the live stream the page follows the pane while it is dragged,
  // the way a window reflows: one resize in flight, the next sent as soon
  // as the frame of the last one is on screen (so the picture never queues
  // sizes it will not show), always for the pane's newest size.
  const liveResizeRef = useRef<{ busy: boolean; want: { w: number; h: number } | null }>({
    busy: false,
    want: null,
  })
  const pumpLiveResize = useCallback(() => {
    const flight = liveResizeRef.current
    if (flight.busy || !flight.want) return
    const want = flight.want
    flight.want = null
    const last = lastSentSizeRef.current
    if (last && Math.abs(last.w - want.w) < 2 && Math.abs(last.h - want.h) < 2) return
    const live = streamRef.current.stream
    if (!live) return
    flight.busy = true
    lastSentSizeRef.current = want
    live.beginResize()
    void resizeBrowser(host.iii, sessionId, want.w, want.h, { deviceScaleFactor: 1, fit: true })
      .then((applied) => (applied ? live.frameShown(applied.width, applied.height, 400) : false))
      .catch(() => false)
      .finally(() => {
        flight.busy = false
        pumpLiveResize()
      })
  }, [host, sessionId])
  const onSurfaceResize = useCallback(
    (width: number, height: number) => {
      lastPaneSizeRef.current = { w: width, h: height }
      // A read-only tab's viewport is not ours to change; the frame
      // letterbox-scales instead.
      if (session.read_only === true) return
      if (deviceRef.current) return
      if (streamRef.current.live && streamRef.current.stream) {
        window.clearTimeout(resizeTimerRef.current)
        liveResizeRef.current.want = { w: width, h: height }
        pumpLiveResize()
        return
      }
      const last = lastSentSizeRef.current
      if (last && Math.abs(last.w - width) < 4 && Math.abs(last.h - height) < 4)
        return
      window.clearTimeout(resizeTimerRef.current)
      resizeTimerRef.current = window.setTimeout(() => {
        lastSentSizeRef.current = { w: width, h: height }
        applyViewport(width, height, 1, undefined, true)
      }, 180)
    },
    [applyViewport, pumpLiveResize, session.read_only],
  )
  useEffect(() => () => window.clearTimeout(resizeTimerRef.current), [])
  // Back in this pane after another one (or a window since closed) sized the
  // shared viewport: when the frame no longer matches the pane, fit it again
  // so the page fills it the way a browser window does. Only on use, never
  // per frame, so two open panes never trade resizes back and forth.
  const liveSizeRef = useRef<{ w: number; h: number } | null>(null)
  liveSizeRef.current = live.frame ? { w: live.frame.width, h: live.frame.height } : null
  const refitPane = useCallback(() => {
    const pane = lastPaneSizeRef.current
    // A live stream knows its viewport without a render (it changes on the
    // data channel); the screencast's is the last frame's.
    const streaming = streamRef.current
    const shown =
      streaming.live && streaming.stream
        ? { w: streaming.stream.viewport.width, h: streaming.stream.viewport.height }
        : liveSizeRef.current
    if (!pane || !shown || annotatingRef.current) return
    if (Math.abs(shown.w - pane.w) < 4 && Math.abs(shown.h - pane.h) < 4) return
    lastSentSizeRef.current = null
    onSurfaceResize(pane.w, pane.h)
  }, [onSurfaceResize])
  // A tab that just woke has a fresh page: start its screencast again and
  // fit the config-sized viewport to the pane.
  const wasAsleepRef = useRef(asleep)
  useEffect(() => {
    if (wasAsleepRef.current && !asleep) {
      setWakeToken((t) => t + 1)
      lastSentSizeRef.current = null
      const pane = lastPaneSizeRef.current
      if (pane && !deviceRef.current) onSurfaceResize(pane.w, pane.h)
    }
    wasAsleepRef.current = asleep
  }, [asleep, onSurfaceResize])
  const applyDevice = useCallback(
    (preset: DevicePreset) => {
      setDevice({
        width: preset.width,
        height: preset.height,
        deviceScaleFactor: preset.deviceScaleFactor,
        mobile: preset.mobile,
        presetId: preset.id,
      })
      applyViewport(
        preset.width,
        preset.height,
        preset.deviceScaleFactor,
        preset.mobile,
      )
    },
    [applyViewport],
  )
  const setDeviceDimensions = useCallback(
    (width: number, height: number) => {
      setDevice((current) => {
        const base = current ?? {
          width,
          height,
          deviceScaleFactor: 1,
          mobile: false,
          presetId: null,
        }
        const next = { ...base, width, height, presetId: null }
        applyViewport(
          next.width,
          next.height,
          next.deviceScaleFactor,
          next.mobile,
        )
        return next
      })
    },
    [applyViewport],
  )
  const rotateDevice = useCallback(() => {
    setDevice((current) => {
      if (!current) return current
      const next = { ...current, width: current.height, height: current.width }
      applyViewport(
        next.width,
        next.height,
        next.deviceScaleFactor,
        next.mobile,
      )
      return next
    })
  }, [applyViewport])
  const resetDevice = useCallback(() => {
    setDevice(null)
    const pane = lastPaneSizeRef.current
    if (pane) {
      lastSentSizeRef.current = pane
      applyViewport(pane.w, pane.h, 1)
    }
  }, [applyViewport])
  const toggleDeviceToolbar = useCallback(() => {
    setShowDevice((v) => {
      const next = !v
      if (!next) resetDevice()
      return next
    })
  }, [resetDevice])

  // Cookie import: read a JSON or Netscape file, let the person pick sites
  // from it, and set the cookies of those.
  const cookieInputRef = useRef<HTMLInputElement>(null)
  const [cookieFile, setCookieFile] = useState<CookieFileSites | null>(null)
  const closeCookieFile = useCallback(() => setCookieFile(null), [])
  const importCookies = useCallback(() => {
    cookieInputRef.current?.click()
  }, [])
  const onCookieFile = useCallback(
    (file: File | undefined) => {
      if (!file) return
      void (async () => {
        try {
          const found = cookieSites(parseCookieFile(await file.text()), Date.now())
          if (found.sites.length === 0)
            throw new Error(
              found.expired > 0
                ? 'every cookie in that file has expired'
                : 'no cookies found in that file',
            )
          setCookieFile(found)
        } catch (err) {
          setActionError(errorMessage(err))
        }
      })()
    },
    [],
  )
  const loadCookies = useCallback(
    async (cookies: BrowserCookie[]) => {
      const { count, refused } = await setBrowserCookies(host.iii, sessionId, cookies)
      setCookieFile(null)
      setActionError(null)
      setActionDone({
        text: loadedSentence(count, cookies, refused),
        whole: refused.length === 0,
      })
    },
    [host, sessionId],
  )
  const copyCookies = useCallback(() => {
    void (async () => {
      try {
        const cookies = await listBrowserCookies(host.iii, sessionId)
        if (!(await copyText(JSON.stringify(cookies, null, 2)))) {
          throw new Error('clipboard unavailable in this context')
        }
        setActionError(null)
        setActionDone({
          text: `Copied ${cookies.length} cookies to the clipboard.`,
          whole: true,
        })
      } catch (err) {
        setActionError(errorMessage(err))
      }
    })()
  }, [host, sessionId])

  // Find in page: the worker keeps the match list in the document; this
  // side keeps the query, the count and the current index for the bar.
  const [find, setFind] = useState<FindState | null>(null)
  const findTimerRef = useRef<number | undefined>(undefined)
  // Responses can land out of order while typing; only the newest request
  // may touch the bar.
  const findRevisionRef = useRef(0)
  const runFind = useCallback(
    (query: string, action: BrowserFindAction) => {
      window.clearTimeout(findTimerRef.current)
      const revision = ++findRevisionRef.current
      void findInBrowserPage(host.iii, sessionId, query, action)
        .then((result) => {
          if (revision !== findRevisionRef.current) return
          setFind((current) =>
            current === null
              ? current
              : { ...current, count: result.count, index: result.index },
          )
        })
        .catch((error: unknown) => {
          if (revision !== findRevisionRef.current) return
          setActionError(errorMessage(error))
        })
    },
    [host, sessionId],
  )
  const openFind = useCallback(() => {
    setFind((current) => current ?? { query: '', count: 0, index: 0 })
  }, [])
  const closeFind = useCallback(() => {
    window.clearTimeout(findTimerRef.current)
    findRevisionRef.current += 1
    setFind(null)
    void findInBrowserPage(host.iii, sessionId, '', 'close').catch(() => {})
  }, [host, sessionId])
  const setFindQuery = useCallback(
    (query: string) => {
      setFind((current) => (current ? { ...current, query } : current))
      window.clearTimeout(findTimerRef.current)
      findTimerRef.current = window.setTimeout(
        () => runFind(query, 'search'),
        FIND_DEBOUNCE_MS,
      )
    },
    [runFind],
  )
  const findRef = useRef(find)
  findRef.current = find
  const stepFind = useCallback(
    (direction: 'next' | 'previous') => {
      const current = findRef.current
      if (!current || current.query.trim() === '') return
      runFind(current.query, direction)
    },
    [runFind],
  )
  useEffect(() => () => window.clearTimeout(findTimerRef.current), [])

  // Zoom belongs to the loaded document, so a navigation resets it in the
  // page; the level the user chose is re-applied when the next page commits.
  // Read only once the page is up: asking a sleeping tab would wake it.
  const [zoom, setZoom] = useState(100)
  const zoomRef = useRef(zoom)
  zoomRef.current = zoom
  useEffect(() => {
    if (asleep) return
    let cancelled = false
    void zoomBrowserPage(host.iii, sessionId, 'read')
      .then((level) => {
        if (!cancelled) setZoom(level)
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [host, sessionId, asleep])
  const applyZoom = useCallback(
    (action: 'in' | 'out' | 'reset' | 'set', level?: number) => {
      void runAction(async () => {
        setZoom(await zoomBrowserPage(host.iii, sessionId, action, level))
      })
    },
    [host, sessionId, runAction],
  )
  useBrowserSessionEvent({
    host,
    enabled: enabled && zoom !== 100,
    functionId: BROWSER_ON_NAVIGATED_FUNCTION_ID,
    sessionId,
    fnId: NAVIGATED_FN,
    onEvent: () => {
      const level = zoomRef.current
      if (level === 100) return
      void zoomBrowserPage(host.iii, sessionId, 'set', level).catch(() => {})
    },
  })

  const takeScreenshot = useCallback(() => {
    void runAction(async () => {
      const shot = await takeBrowserScreenshot(host.iii, sessionId)
      if (!shot?.dataUrl) throw new Error('no image came back')
      downloadFile(
        fileFromBase64(
          shot.dataUrl.split(',')[1] ?? '',
          screenshotFileName(shot.url),
          'image/jpeg',
        ),
      )
    })
  }, [host, sessionId, runAction])
  const screenshotToChat = useCallback(() => {
    if (!host.chat?.compose) return
    void runAction(async () => {
      const shot = await takeBrowserScreenshot(host.iii, sessionId)
      if (!shot?.dataUrl) throw new Error('no image came back')
      host.chat?.compose?.({
        files: [
          fileFromBase64(
            shot.dataUrl.split(',')[1] ?? '',
            screenshotFileName(shot.url),
            'image/jpeg',
          ),
        ],
      })
    })
  }, [host, sessionId, runAction])
  const printToPdf = useCallback(() => {
    void runAction(async () => {
      const pdf = await printBrowserPageToPdf(host.iii, sessionId)
      downloadFile(fileFromBase64(pdf.data, pdf.file_name, 'application/pdf'))
    })
  }, [host, sessionId, runAction])

  // A download that begins from a link in the page shows the same way.
  const downloadCount = useDownloadCount(host, sessionId, enabled, showDownloads)
  const [confirmingClear, setConfirmingClear] = useState(false)
  const [showDoctor, setShowDoctor] = useState(false)
  const clearSiteData = useCallback(() => {
    void runAction(async () => {
      const cleared = await clearBrowserData(host.iii, sessionId)
      setActionError(
        cleared.length > 0
          ? `cleared ${cleared.join(', ')} for this site`
          : 'nothing to clear for this site',
      )
      handleHistory('reload')
    })
  }, [host, sessionId, runAction, handleHistory])

  const urlInputRef = useRef<HTMLInputElement>(null)
  // A new tab opens with the address bar focused, like a browser's.
  // biome-ignore lint/correctness/useExhaustiveDependencies: on mount only
  useEffect(() => {
    if (shownUrl === '' && !session.read_only) urlInputRef.current?.focus()
  }, [])

  useEffect(() => {
    if (!actionsRef) return
    actionsRef.current = {
      focusUrl: () => {
        urlInputRef.current?.focus()
        urlInputRef.current?.select()
      },
      toggleAnnotate,
      annotating: () => annotatingRef.current,
      annotationCount: () => annotationsRef.current.length,
      sendAnnotations,
      downloadAnnotations,
      clearAnnotations,
      findInPage: openFind,
      zoom: applyZoom,
      takeScreenshot,
      screenshotToChat,
      printToPdf,
      clearSiteData: () => setConfirmingClear(true),
      toggleDevtools,
      showDownloads,
      toggleDeviceToolbar,
      importCookies,
      copyCookies,
      showDiagnostics: () => setShowDoctor(true),
      saveSet,
      openSavedSets: () => onOpenSavedSets?.(),
    }
    return () => {
      actionsRef.current = null
    }
  }, [
    actionsRef,
    toggleAnnotate,
    sendAnnotations,
    downloadAnnotations,
    clearAnnotations,
    openFind,
    applyZoom,
    takeScreenshot,
    screenshotToChat,
    printToPdf,
    toggleDevtools,
    showDownloads,
    toggleDeviceToolbar,
    importCookies,
    copyCookies,
    saveSet,
    onOpenSavedSets,
  ])

  const paneBody = (pane: DevtoolsPane) =>
    pane === 'console' ? (
      <ConsolePanel host={host} sessionId={sessionId} enabled={enabled} />
    ) : pane === 'network' ? (
      <NetworkPanel host={host} sessionId={sessionId} enabled={enabled} />
    ) : pane === 'downloads' ? (
      <DownloadsPanel host={host} sessionId={sessionId} enabled={enabled} />
    ) : (
      <HistoryPanel host={host} sessionId={sessionId} enabled={enabled} />
    )

  const viewportLabel = asleep ? 'Opening the page…' : 'Loading…'
  // A tab still on about:blank is a new tab: it shows the new-tab surface in
  // the theme's colours (not Chromium's white blank page) until a load starts.
  const newTab = shownUrl === '' && !loading && !annotating
  const marks = annotations.length

  return (
    <section
      className={cn(
        'br-ui-stage',
        session.incognito && 'is-incognito',
        session.read_only && 'is-readonly',
      )}
      aria-label={`browser tab ${sessionId}`}
    >
      <div className="br-ui-browser-frame">
        <form
          className={cn(uiClasses.toolbar, 'br-ui-toolbar')}
          onSubmit={(event) => {
            event.preventDefault()
            submitUrl()
          }}
        >
          <fieldset
            className="br-ui-history-controls"
            aria-label="browser history controls"
          >
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={() => handleHistory('back')}
              title="back"
              aria-label="back"
            >
              <ArrowLeft size={16} aria-hidden />
            </button>
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={() => handleHistory('forward')}
              title="forward"
              aria-label="forward"
            >
              <ArrowRight size={16} aria-hidden />
            </button>
            <button
              type="button"
              className="br-ui-chrome-btn"
              onClick={() => handleHistory('reload')}
              title="reload"
              aria-label="reload"
            >
              <RotateCw size={16} aria-hidden />
            </button>
          </fieldset>
          <div
            className={cn(
              'br-ui-address',
              urlFocused && 'is-focused',
              !urlFocused && urlDraft !== '' && 'is-display',
            )}
          >
            <SiteIcon
              url={urlFocused ? '' : urlDraft}
              incognito={session.incognito === true}
            />
            {!urlFocused && urlDraft !== '' ? (
              <span className="br-ui-url-display" aria-hidden>
                <span className="br-ui-url-host">{displayUrl(urlDraft).host}</span>
                <span className="br-ui-url-rest">{displayUrl(urlDraft).rest}</span>
              </span>
            ) : null}
            <Input
              ref={urlInputRef}
              name="browser-url"
              value={urlDraft}
              onChange={setUrlDraft}
              preserveCase
              placeholder={
                session.incognito
                  ? 'Search or type a URL — incognito'
                  : 'Search or type a URL'
              }
              aria-label="page url"
              onFocus={(event) => {
                urlFocusedRef.current = true
                setUrlFocused(true)
                event.currentTarget.select()
              }}
              onBlur={() => {
                urlFocusedRef.current = false
                setUrlFocused(false)
                // Typing abandoned: fall back to where the tab really is (or
                // to the address just submitted, while it loads).
                setUrlDraft(pendingUrlRef.current ?? shownUrl)
              }}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  setUrlDraft(shownUrl)
                  event.currentTarget.blur()
                }
              }}
              className="br-ui-url-input"
            />
            {session.read_only ? (
              <Badge variant="warn">read-only</Badge>
            ) : null}
          </div>
          {session.incognito ? (
            <span className="br-ui-incognito-pill" title="Incognito tab: nothing is saved">
              <HatGlasses size={16} aria-hidden />
              Incognito
            </span>
          ) : null}
          <button
            type="button"
            onClick={toggleAnnotate}
            aria-pressed={annotating}
            aria-label={annotating ? 'stop annotating' : 'annotate the view'}
            title={
              annotating
                ? 'annotating: click an element to drop a pin on it, esc ends'
                : 'annotate: freeze the view and pin elements with notes'
            }
            className={cn(
              'br-ui-chrome-btn',
              annotating && 'is-on',
              !annotating && marks > 0 && 'has-marks',
            )}
          >
            <MessageSquarePlus size={16} aria-hidden />
            {!annotating && marks > 0 ? (
              <span className="br-ui-chrome-badge">{marks}</span>
            ) : null}
          </button>
          <button
            type="button"
            className="br-ui-chrome-btn"
            onClick={openCurrentPage}
            title="open page in your own browser"
            aria-label="open page in your own browser"
          >
            <ExternalLink size={16} aria-hidden />
          </button>
          <PageMenu
            zoom={zoom}
            devtoolsOpen={devtoolsOpen}
            canSendToChat={typeof host.chat?.compose === 'function'}
            canCopySignIns={onCopySignIns !== undefined}
            actions={{
              newTab: () => onNewTab(false),
              newIncognitoTab: () => onNewTab(true),
              findInPage: openFind,
              takeScreenshot,
              screenshotToChat,
              printToPdf,
              zoomIn: () => applyZoom('in'),
              zoomOut: () => applyZoom('out'),
              zoomReset: () => applyZoom('reset'),
              toggleDevtools,
              showDownloads,
              clearSiteData: () => setConfirmingClear(true),
              toggleDeviceToolbar,
              importCookies,
              copySignIns: () => onCopySignIns?.(),
              copyCookies,
              showDiagnostics: () => setShowDoctor(true),
              openSavedSets: () => onOpenSavedSets?.(),
            }}
          />
          <button type="submit" className="br-ui-visually-hidden" tabIndex={-1}>
            navigate to address
          </button>
        </form>
        <div
          className={cn('br-ui-progress', loading && 'is-loading')}
          role="progressbar"
          aria-label="page loading"
          aria-hidden={!loading}
        />

        {actionError ? (
          <div className="br-ui-banner" role="alert">
            <StatusPanel variant="alert" headline={actionError} />
            <Button variant="ghost" size="sm" onClick={() => setActionError(null)}>
              Dismiss
            </Button>
          </div>
        ) : null}
        {actionDone ? (
          <div className="br-ui-banner" role="status">
            <StatusPanel
              variant={actionDone.whole ? 'success' : 'warn'}
              headline={actionDone.text}
            />
            <Button variant="ghost" size="sm" onClick={() => setActionDone(null)}>
              Dismiss
            </Button>
          </div>
        ) : null}

        {find ? (
          <FindBar
            state={find}
            onQuery={setFindQuery}
            onNext={() => stepFind('next')}
            onPrevious={() => stepFind('previous')}
            onClose={closeFind}
          />
        ) : null}
        <ConfirmDialog
          open={confirmingClear}
          onOpenChange={setConfirmingClear}
          title="Clear cookies and site data?"
          description="Cookies and storage for the site this tab is on, plus the cache, are cleared and the page reloads. Other sites stay signed in. Settings has the button that clears everything."
          confirmLabel="Clear"
          onConfirm={clearSiteData}
        />
        {cookieFile ? (
          <CookieFileDialog
            file={cookieFile}
            incognito={session.incognito === true}
            onLoad={loadCookies}
            onClose={closeCookieFile}
          />
        ) : null}
        <DoctorDialog
          host={host}
          open={showDoctor}
          onOpenChange={setShowDoctor}
        />
        {showDevice ? (
          <DeviceToolbar
            device={
              device ?? {
                width: lastPaneSizeRef.current?.w ?? 0,
                height: lastPaneSizeRef.current?.h ?? 0,
                deviceScaleFactor: 1,
                mobile: false,
                presetId: null,
              }
            }
            onPreset={applyDevice}
            onDimensions={setDeviceDimensions}
            onRotate={rotateDevice}
            onReset={resetDevice}
          />
        ) : null}
        <HandoffBar host={host} sessionId={sessionId} handoffs={handoffs} />
        <input
          ref={cookieInputRef}
          type="file"
          accept=".json,.txt,application/json,text/plain"
          className="br-ui-visually-hidden"
          onChange={(event) => {
            onCookieFile(event.target.files?.[0])
            event.target.value = ''
          }}
        />
        {annotating || marks > 0 ? (
          <Toolbar
            aria-label="annotation tools"
            end={
              <>
                {marks > 0 ? (
                  <>
                    <Button
                      variant="primary"
                      size="sm"
                      onClick={sendAnnotations}
                      disabled={sending || typeof host.chat?.compose !== 'function'}
                      title="send the pins to the chat, one attachment each (⌘↵)"
                    >
                      {sending ? 'Sending…' : `Send ${marks} to chat`}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={saveSet}
                      disabled={saving}
                      title="save this set for later; anyone on this engine can reopen it"
                    >
                      {saving ? 'Saving…' : 'Save'}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={downloadAnnotations}
                      title="save the frozen view with its pins as a PNG"
                    >
                      Download
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={clearAnnotations}
                      title="drop every mark"
                    >
                      Clear
                    </Button>
                  </>
                ) : null}
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={toggleAnnotate}
                  title={annotating ? 'back to the live view' : 'resume annotating'}
                >
                  {annotating ? 'Done' : 'Resume'}
                </Button>
              </>
            }
          >
            {annotating ? (
              <>
                <SegmentedControl<AnnotationTool>
                  variant="radio"
                  value={tool}
                  onChange={setTool}
                  options={[
                    {
                      value: 'pin',
                      label: 'Pin',
                      title: 'Drop a numbered pin on a spot',
                    },
                    {
                      value: 'select',
                      label: 'Element',
                      title: 'Click an element to box it and label its selector',
                    },
                    {
                      value: 'rect',
                      label: 'Box',
                      title: 'Drag a rectangle, then add a note',
                    },
                    {
                      value: 'arrow',
                      label: 'Arrow',
                      title: 'Drag an arrow, then add a note',
                    },
                  ]}
                  aria-label="annotation tool"
                />
                <span className="br-ui-annot-hint">{TOOL_HINTS[tool]} Esc ends.</span>
                <span className="br-ui-annot-swatches">
                  {SHAPE_COLORS.map((c) => (
                    <button
                      key={c}
                      type="button"
                      aria-pressed={drawColor === c}
                      aria-label={`colour ${c}`}
                      className={cn(
                        'br-ui-annot-swatch',
                        drawColor === c && 'is-on',
                      )}
                      style={{ background: c }}
                      onClick={() => {
                        setDrawColor(c)
                        const id = selectedAnnotation
                        if (id)
                          setAnnotations((list) =>
                            list.map((a) =>
                              a.id === id && (a.kind ?? 'pin') !== 'pin'
                                ? { ...a, color: c }
                                : a,
                            ),
                          )
                      }}
                    />
                  ))}
                </span>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setAnnotations((list) => undoAnnotation(list))}
                  disabled={marks === 0}
                  title="undo the last mark"
                >
                  Undo
                </Button>
              </>
            ) : (
              <span className="br-ui-annot-hint">
                {marks} {marks === 1 ? 'mark' : 'marks'} pinned on the frozen
                view
              </span>
            )}
          </Toolbar>
        ) : null}
        <div className="br-ui-vp-wrap">
          <Viewport
            frame={annotating && frozen ? frozen : live.frame}
            loading={live.loading && !stream.live}
            stream={stream.stream}
            streamLive={stream.live}
            anchored={!device && session.read_only !== true}
            emptyLabel={viewportLabel}
            error={live.error}
            annotation={viewportAnnotation}
            onSurfaceResize={onSurfaceResize}
            onEngage={refitPane}
            onClickAt={handleClickAt}
            onScrollAt={handleScrollAt}
            onTextInput={handleTextInput}
            onPressKey={handlePressKey}
            requestHint={requestHint}
          />
          {newTab ? (
            <div className="br-ui-ntp">
              <p className="br-ui-ntp-title">
                {session.incognito ? 'You’re incognito' : 'Where to?'}
              </p>
              <button
                type="button"
                className="br-ui-ntp-focus"
                onClick={() => {
                  urlInputRef.current?.focus()
                  urlInputRef.current?.select()
                }}
              >
                <Search size={18} aria-hidden />
                <span>Search or type a URL</span>
                <kbd className="br-ui-ntp-kbd">⌘L</kbd>
              </button>
              <p className="br-ui-ntp-body">
                {session.incognito
                  ? 'Nothing this tab visits is saved: no history, no cookies, no site data.'
                  : 'The agent can drive this tab too: ask it to open a page.'}
              </p>
            </div>
          ) : null}
        </div>

        {devtoolsOpen ? (
          <div className="br-ui-dock">
            <div className="br-ui-dock-head">
              <SegmentedControl<DevtoolsPane>
                variant="tabs"
                value={devtoolsPane}
                onChange={setDevtoolsPane}
                options={DEVTOOLS_PANES.map((pane) => ({
                  value: pane,
                  label:
                    pane === 'downloads' && downloadCount > 0
                      ? `Downloads ${downloadCount}`
                      : PANE_LABELS[pane],
                }))}
                aria-label="Developer tools"
              />
              <IconButton
                label="hide developer tools"
                className="br-ui-dock-toggle"
                onClick={() => setDevtoolsOpen(false)}
              >
                <X size={16} aria-hidden />
              </IconButton>
            </div>
            <div className="br-ui-dock-body">{paneBody(devtoolsPane)}</div>
          </div>
        ) : null}
      </div>
    </section>
  )
}

/** The address bar's leading icon: what the connection is (a lock for
 * https, a warning for plain http off a local host, an info dot for a dev
 * server, a page for a file), a search glass on an empty tab or while
 * typing, the hat and glasses on an incognito tab. */
function SiteIcon({ url, incognito }: { url: string; incognito: boolean }) {
  if (incognito) return <HatGlasses size={16} aria-hidden className="br-ui-address-icon" />
  const security = siteSecurity(url)
  const label =
    security === 'secure'
      ? 'Connection is secure'
      : security === 'insecure'
        ? 'Not secure'
        : security === 'local'
          ? 'Local page'
          : undefined
  const Icon =
    security === 'secure'
      ? Lock
      : security === 'insecure'
        ? TriangleAlert
        : security === 'local'
          ? Info
          : security === 'file'
            ? FileText
            : url
              ? Globe
              : Search
  return (
    <span
      className={cn('br-ui-address-icon', security === 'insecure' && 'is-insecure')}
      title={label}
    >
      <Icon size={16} aria-hidden />
      {security === 'insecure' ? <span className="br-ui-address-warn">Not secure</span> : null}
    </span>
  )
}

