/**
 * The `computer` page: the standard page chrome (PageShell/PageHeader
 * from @iii-dev/console-ui) over a session rail and a screencast-fed live
 * desktop. The viewport forwards every click, scroll and keystroke back as
 * `computer::act`, so the page is a working desktop rather than a screenshot
 * gallery. Deliberately NO page-level keyboard shortcuts: while the surface
 * is focused, keys belong to the desktop (shift+esc is the one way out,
 * handled inside the viewport itself).
 *
 * Layout adapts to the width the page HAS (a ResizeObserver on its own body
 * row, not a viewport media query — the console can host it in panes of any
 * size). Wide: the rail (session list, + for a new desktop) is a collapsible
 * navigation column beside the desktop workspace, which shows the open
 * desktop or, with none open, the launcher. Under 720px (useContainerNarrow)
 * it becomes a drill-in flow: the session list fills the width, and opening a
 * session (or New desktop, at the foot of the list) swaps it for the
 * full-width stage with a ← back button. The screencast and its frame
 * observer live in the viewport, so they run only while it is shown (a
 * narrow pane parked on the list streams nothing) and a new frame repaints
 * the viewport alone. Stop sits in the open desktop's header at every width,
 * and asks first for a sandbox, whose desktop it throws away.
 */

import {
  Button,
  Eyebrow,
  type Host,
  IconButton,
  LiveBadge,
  PageHeader,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  StatusBar,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, useWorkerLive } from '@iii-dev/console-ui/hooks'
import {
  ChevronLeft,
  Hand,
  ImageOff,
  Keyboard,
  Monitor,
  MousePointerClick,
  Plus,
} from '@iii-workers/icons'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { createActQueue } from '../lib/actQueue'
import {
  type ActPayload,
  act,
  DISPLAYS_FUNCTION_ID,
  LIFECYCLE_FUNCTION_IDS,
  listDisplays,
  listSessions,
  SESSIONS_LIST_FUNCTION_ID,
  type StartSessionInput,
  startSession,
  stopSession,
} from '../lib/computer'
import { explainError } from '../lib/explain-error'
import { asSentence, formatAge } from '../lib/format'
import { claimOnPage } from '../overlay/store'
import { Launcher, type LauncherHandle } from './Launcher'
import { SessionRail, type SessionRow, sessionRow } from './SessionRail'
import { type PointerMode, Viewport, type ViewportHandle } from './Viewport'

/** Where the person's own choice of pointer mode is kept (this browser). */
const POINTER_MODE_KEY = 'iii.computer.pointer-mode'
/**
 * Without a choice, a picture drawn under half its real size starts in
 * Trackpad (its targets are too small to hit with a finger), a larger one in
 * Touch.
 */
const TRACKPAD_BELOW_SCALE = 0.5

/** A mouse (or trackpad) is the main pointer: the same test the stylesheet uses. */
const MOUSE_FIRST = '(hover: hover) and (pointer: fine)'

function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(
    () => typeof window !== 'undefined' && window.matchMedia(query).matches,
  )
  useEffect(() => {
    const list = window.matchMedia(query)
    const update = () => setMatches(list.matches)
    update()
    list.addEventListener('change', update)
    return () => list.removeEventListener('change', update)
  }, [query])
  return matches
}

function readPointerMode(): PointerMode | null {
  try {
    const kept = window.localStorage.getItem(POINTER_MODE_KEY)
    return kept === 'touch' || kept === 'trackpad' ? kept : null
  } catch {
    return null
  }
}

const NO_SESSIONS: SessionRow[] = []

export function ComputerPage({
  host,
  panelSide = 'left',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  // `computer::sessions::list`, re-read on every call of
  // computer::on-session-started / computer::on-session-stopped.
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  const { data, loading, error, live, refresh, fresh } = useWorkerLive({
    iii: host.iii,
    sources: LIFECYCLE_FUNCTION_IDS,
    fetch: async () => (await listSessions(host.iii)).map(sessionRow),
    handlerId: `iii::computer-ui::lifecycle::${instance}`,
    remember: [SESSIONS_LIST_FUNCTION_ID],
  })
  const displays = useWorkerLive({
    iii: host.iii,
    sources: [],
    fetch: () => listDisplays(host.iii),
    handlerId: `iii::computer-ui::displays::${instance}`,
    remember: [DISPLAYS_FUNCTION_ID],
  })
  const sessions = data ?? NO_SESSIONS
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [starting, setStarting] = useState(false)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [startError, setStartError] = useState<string | null>(null)

  const { ref: rootRef, narrow } = useContainerNarrow()
  // Narrow-mode drill-in: true once a session was explicitly opened (row
  // click or a start), false after ← back. Wide mode renders both panes
  // regardless, so the flag is harmless there.
  const [drilled, setDrilled] = useState(false)
  // The stage shows the launcher instead of the selected desktop (+, or no
  // desktop open at all).
  const [launching, setLaunching] = useState(false)

  // A session selected the moment it starts is not in the list yet; hold it
  // until the refresh lands so the selection does not bounce back to the old
  // session and then away again.
  const pendingIdRef = useRef<string | null>(null)

  // Selection follows the session list: keep the current pick while it lives,
  // otherwise fall back to the newest session.
  useEffect(() => {
    if (!fresh) return
    setSelectedId((current) => {
      const live = current && sessions.some((s) => s.session_id === current)
      if (live) {
        pendingIdRef.current = null
        return current
      }
      if (current && current === pendingIdRef.current) return current
      pendingIdRef.current = null
      return sessions.length > 0
        ? sessions[sessions.length - 1].session_id
        : null
    })
  }, [fresh, sessions])

  // The drilled-into session can die underneath us (stopped from chat or
  // another tab): drill back out to the list rather than silently showing
  // whichever session the selection fell back to. A session still waiting
  // to appear in the list (pendingIdRef) is not dead — keep the viewport.
  useEffect(() => {
    if (!fresh || !drilled || launching || selectedId === null) return
    const alive = sessions.some((s) => s.session_id === selectedId)
    if (!alive && pendingIdRef.current !== selectedId) setDrilled(false)
  }, [fresh, sessions, drilled, launching, selectedId])

  const selected = useMemo(
    () => sessions.find((s) => s.session_id === selectedId) ?? null,
    [sessions, selectedId],
  )

  // The stage holds the launcher until a desktop is open, or while + asks
  // for a new one.
  const showLauncher = launching || selected === null
  // Narrow: one pane at a time — the rail (list) or the stage.
  const stageVisible = !narrow || (drilled && (launching || selected !== null))
  const railVisible = !narrow || !stageVisible

  // The desktop shown here gets no corner preview in this window, even when
  // its own viewport input calls computer::on-activity.
  useEffect(() => {
    if (fresh && stageVisible && !showLauncher && selectedId)
      return claimOnPage(selectedId)
  }, [fresh, stageVisible, showLauncher, selectedId])

  const viewportRef = useRef<ViewportHandle>(null)
  const [keyboardOpen, setKeyboardOpen] = useState(false)
  const [zoomLevel, setZoomLevel] = useState(1)
  // Touch or Trackpad: the person's choice, else picked by how small the
  // picture is drawn (unknown until the first frame: a narrow pane guesses).
  const [pointerChoice, setPointerChoice] = useState<PointerMode | null>(
    readPointerMode,
  )
  const [fitScale, setFitScale] = useState(0)
  // With a mouse first there is no choice to make: the picture is the
  // desktop, and the switch is not shown.
  const mouseFirst = useMediaQuery(MOUSE_FIRST)
  const pointerMode: PointerMode = mouseFirst
    ? 'touch'
    : (pointerChoice ??
      ((fitScale > 0 ? fitScale < TRACKPAD_BELOW_SCALE : narrow)
        ? 'trackpad'
        : 'touch'))
  const choosePointerMode = useCallback((mode: PointerMode) => {
    setPointerChoice(mode)
    try {
      window.localStorage.setItem(POINTER_MODE_KEY, mode)
    } catch {
      // Not kept past this page: the choice still holds while it is open.
    }
  }, [])

  // One queue per desktop: acts go out in order, one at a time (see
  // lib/actQueue), and a desktop that stops answering holds up only itself.
  const actQueuesRef = useRef(new Map<string, (payload: ActPayload) => void>())
  const runAct = useCallback(
    (payload: ActPayload) => {
      if (!selectedId) return
      const sessionId = selectedId
      let queue = actQueuesRef.current.get(sessionId)
      if (!queue) {
        queue = createActQueue(
          (next) => act(host.iii, sessionId, next),
          (err) => setActionError(errorMessage(err)),
        )
        actQueuesRef.current.set(sessionId, queue)
      }
      queue(payload)
    },
    [host, selectedId],
  )

  const openSession = useCallback((sessionId: string) => {
    setSelectedId(sessionId)
    setLaunching(false)
    setDrilled(true)
  }, [])

  const openLauncher = useCallback(() => {
    setLaunching(true)
    setDrilled(true)
  }, [])

  const handleStart = async (input: StartSessionInput) => {
    setStarting(true)
    setActionError(null)
    setStartError(null)
    try {
      const started = await startSession(host.iii, input)
      pendingIdRef.current = started.session_id
      setSelectedId(started.session_id)
      setLaunching(false)
      setDrilled(true)
    } catch (err) {
      // Said in the launcher, under the button that was pressed.
      setStartError(errorMessage(err))
    } finally {
      setStarting(false)
      refresh()
    }
  }

  // One banner: whatever the last action said, else whatever the list said.
  const problem = actionError ?? error

  const handleStop = async (sessionId: string) => {
    setBusyId(sessionId)
    try {
      await stopSession(host.iii, sessionId)
    } catch (err) {
      setActionError(errorMessage(err))
    } finally {
      setBusyId(null)
      refresh()
    }
  }

  // Stopping a sandbox throws its desktop away, so it asks first; a desktop
  // on this machine or a remote one only disconnects, and stops at once.
  const { confirm, dialog: confirmDialog } = useConfirm()
  const currentSessions = useRef(data)
  currentSessions.current = fresh ? data : null
  const requestStop = async (session: SessionRow) => {
    if (!currentSessions.current) return
    if (session.sandbox) {
      const stop = await confirm({
        title: `Stop ${session.session_id}?`,
        description:
          'It is a sandbox: the desktop and everything in it are thrown away.',
        confirmLabel: 'Stop and throw away',
        cancelLabel: 'Keep it running',
        tone: 'danger',
      })
      if (!stop) return
      if (!currentSessions.current?.some(
        (s) => s.session_id === session.session_id && s.created_ms === session.created_ms,
      )) return
    }
    await handleStop(session.session_id)
  }

  // The launcher owns its own mode/fields; a page-level command submits
  // whatever the user currently has set through this handle, or opens it.
  const launcherRef = useRef<LauncherHandle>(null)

  // A palette "computer-sessions" row (or any other host.panels.open caller)
  // selects a session by id through the standard panelContext channel.
  const appliedContextRef = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    appliedContextRef.current = panelContext.id
    const context = panelContext.context
    const sessionId =
      context && typeof context === 'object' && !Array.isArray(context)
        ? (context as Record<string, unknown>).sessionId
        : null
    if (typeof sessionId === 'string' && sessionId) openSession(sessionId)
  }, [panelContext, openSession])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'start-session',
          title: 'Start session',
          detail:
            'Start a desktop with the launcher settings, or open the launcher',
          keywords: ['new', 'desktop'],
          enabled: () => !starting,
          run: () =>
            launcherRef.current ? launcherRef.current.submit() : openLauncher(),
        },
        {
          id: 'stop-session',
          title: 'Stop session',
          detail: 'Stop the selected desktop session',
          keywords: ['close', 'end'],
          enabled: () => fresh && selected !== null && busyId === null,
          run: () => {
            if (fresh && selected && busyId === null) void requestStop(selected)
          },
        },
      ]),
    [commands, starting, fresh, selected, busyId, openLauncher],
  )

  return (
    <PageShell className="cp-ui-shell">
      <PageHeader
        icon={<Monitor size={16} aria-hidden />}
        title="Computer"
        description="Live desktops you can watch and drive"
        actions={
          data && !fresh ? (
            <small>{loading ? 'Updating…' : 'Could not update sessions'}</small>
          ) : (
            <LiveBadge
              live={live}
              title={
                live
                  ? 'live — observing the session lifecycle functions; the rail updates as sessions start and stop'
                  : 'not live — the session lifecycle observers are unavailable; the session list refreshes when this tab is focused'
              }
            />
          )
        }
        onClose={onRequestClose}
      />

      <div
        className={`cp-ui-browser${narrow ? ' narrow' : ''}${panelSide === 'right' ? ' right' : ''}`}
        ref={rootRef}
      >
        {problem ? (
          // Floats over the top of the area: an error that lands late must
          // not push the rail and the stage down under the pointer.
          <StatusPanel
            variant="alert"
            role="alert"
            className="cp-ui-problem"
            headline={explainError(problem).headline}
            detail={explainError(problem).detail}
            action={
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setActionError(null)
                  refresh()
                }}
              >
                Dismiss
              </Button>
            }
          />
        ) : null}
        {railVisible ? (
          <PageSidebar
            label="sessions"
            side={panelSide}
            collapsible
            storageKey="computer:sessions"
            defaultWidth={280}
            narrow={narrow}
            className="cp-ui-rail"
            header={
              <div className="cp-ui-col-head">
                <Eyebrow as="span">sessions</Eyebrow>
                {loading && sessions.length === 0 ? null : (
                  <span className="count">{sessions.length}</span>
                )}
                {narrow ? null : (
                  <IconButton label="New desktop" onClick={openLauncher}>
                    <Plus size={16} aria-hidden />
                  </IconButton>
                )}
              </div>
            }
          >
            <div className="cp-ui-rail-scroll">
              <SessionRail
                sessions={sessions}
                fresh={fresh}
                selectedId={showLauncher ? null : selectedId}
                loading={loading}
                busyId={busyId}
                onSelect={openSession}
                onStop={narrow ? undefined : (s) => void requestStop(s)}
                onNew={narrow ? openLauncher : undefined}
              />
            </div>
            {narrow && sessions.length > 0 ? (
              // In thumb reach, under the list (the empty list has its own).
              <div className="cp-ui-rail-foot">
                <Button
                  variant="secondary"
                  size="lg"
                  className="cp-ui-rail-new"
                  onClick={openLauncher}
                >
                  <Plus size={16} aria-hidden />
                  New desktop
                </Button>
              </div>
            ) : null}
          </PageSidebar>
        ) : null}

        {stageVisible ? (
          <section className="cp-ui-stage" aria-label="desktop workspace">
            {!showLauncher && selected ? (
              <>
                <header className="cp-ui-doc-head">
                  {narrow ? (
                    <IconButton
                      label="back to session list"
                      onClick={() => setDrilled(false)}
                    >
                      <ChevronLeft size={16} aria-hidden />
                    </IconButton>
                  ) : null}
                  <div className="cp-ui-doc-identity">
                    <span
                      className="cp-ui-doc-name"
                      title={selected.session_id}
                    >
                      <span className="txt">{selected.session_id}</span>
                    </span>
                    <span className="cp-ui-doc-crumb" title={selected.location}>
                      {selected.location} · {selected.os}
                    </span>
                  </div>
                  <Button
                    variant="secondary"
                    size="sm"
                    className="cp-ui-doc-stop"
                    disabled={!fresh || busyId === selected.session_id}
                    onClick={() => void requestStop(selected)}
                  >
                    Stop
                  </Button>
                </header>
                <div
                  className="cp-ui-stage-body"
                  data-unmount-when-left={fresh && selected.coordinates?.supported !== false ? '' : undefined}
                >
                  {!fresh ? null : selected.coordinates?.supported === false ? (
                    // No screenshots and no coordinate input here (a
                    // Wayland desktop): say so, rather than wait for a
                    // picture that never comes.
                    <div className="cp-ui-nopic">
                      <StatusPanel
                        variant="info"
                        icon={<ImageOff size={16} aria-hidden />}
                        headline="This desktop has no live picture"
                        detail={
                          <>
                            {asSentence(
                              selected.coordinates.reason ??
                                'it takes no screenshots or clicks by position',
                            )}{' '}
                            Agents can still read and use its apps through
                            accessibility (computer::observe, computer::find).
                            To watch and drive it from here, use a sandbox
                            desktop or an X11 session.
                          </>
                        }
                      />
                    </div>
                  ) : (
                    <Viewport
                      // One per desktop: a gesture still held when the page
                      // switches must not land on the next one.
                      key={selected.session_id}
                      ref={viewportRef}
                      host={host}
                      sessionId={selected.session_id}
                      interactive
                      onClickAt={(x, y, button, repeat) =>
                        runAct({
                          action:
                            button === 'right'
                              ? 'right_click'
                              : // A macOS desktop reads a double click off the
                                // count each posted click carries, never off
                                // their timing: a double tap says so there.
                                repeat && selected.os === 'macos'
                                ? 'double_click'
                                : 'click',
                          x,
                          y,
                        })
                      }
                      onDoubleClickAt={(x, y) =>
                        runAct({ action: 'double_click', x, y })
                      }
                      onScrollAt={(x, y, notches) =>
                        runAct({ action: 'scroll', x, y, scroll_y: notches })
                      }
                      onDrag={(from, to) =>
                        runAct({
                          action: 'drag',
                          x: from.x,
                          y: from.y,
                          to_x: to.x,
                          to_y: to.y,
                        })
                      }
                      onTextInput={(text) => runAct({ action: 'type', text })}
                      onPressKeys={(keys) => runAct({ action: 'press', keys })}
                      onKeyboardChange={setKeyboardOpen}
                      onZoomChange={setZoomLevel}
                      pointerMode={pointerMode}
                      onFitScaleChange={setFitScale}
                    />
                  )}
                </div>
                <StatusBar
                  as="footer"
                  className="cp-ui-status"
                  end={
                    !fresh || selected.coordinates?.supported === false ? null : (
                      <>
                        <span className="cp-ui-hint cp-ui-hint-mouse">
                          Click the desktop to control it
                        </span>
                        <span className="cp-ui-hint cp-ui-hint-mouse">
                          Shift+Esc releases it
                        </span>
                        {pointerMode === 'touch' ? (
                          <span className="cp-ui-hint cp-ui-hint-touch">
                            Hold to right-click · two fingers scroll · pinch to
                            zoom
                          </span>
                        ) : null}
                        {zoomLevel > 1 ? (
                          <Button
                            variant="secondary"
                            size="sm"
                            className="cp-ui-zoom"
                            aria-label={`Zoomed ${zoomLevel}×: back to fit`}
                            // Keeps focus where it is (the soft keyboard's
                            // field, or the desktop for a hardware keyboard).
                            onMouseDown={(event) => event.preventDefault()}
                            onClick={() => viewportRef.current?.fitZoom()}
                          >
                            {zoomLevel}× · Fit
                          </Button>
                        ) : null}
                        <fieldset
                          className="cp-ui-mode"
                          aria-label="How touch drives the desktop"
                        >
                          {(
                            [
                              ['touch', 'Touch', Hand],
                              ['trackpad', 'Trackpad', MousePointerClick],
                            ] as const
                          ).map(([mode, label, Icon]) => (
                            <Button
                              key={mode}
                              variant={
                                pointerMode === mode ? 'secondary' : 'ghost'
                              }
                              size="sm"
                              aria-pressed={pointerMode === mode}
                              // Keeps focus where it is (the soft keyboard).
                              onMouseDown={(event) => event.preventDefault()}
                              onClick={() => choosePointerMode(mode)}
                            >
                              <Icon size={16} aria-hidden />
                              {label}
                            </Button>
                          ))}
                        </fieldset>
                        <IconButton
                          className="cp-ui-keyboard"
                          size="sm"
                          label={
                            keyboardOpen ? 'Hide keyboard' : 'Show keyboard'
                          }
                          aria-pressed={keyboardOpen}
                          // Keeps focus in the hidden field, so a tap here
                          // closes the keyboard instead of reopening it.
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => viewportRef.current?.toggleKeyboard()}
                        >
                          <Keyboard size={16} aria-hidden />
                        </IconButton>
                      </>
                    )
                  }
                >
                  {selected.screen.width > 0 ? (
                    <span className="cp-ui-fact">
                      {selected.screen.width}x{selected.screen.height}
                    </span>
                  ) : null}
                  <span className="cp-ui-fact">
                    {formatAge(selected.last_used_ms)}
                  </span>
                </StatusBar>
              </>
            ) : (
              <>
                {narrow && sessions.length > 0 ? (
                  <header className="cp-ui-doc-head">
                    <IconButton
                      label="back to session list"
                      onClick={() => {
                        setLaunching(false)
                        setDrilled(false)
                      }}
                    >
                      <ChevronLeft size={16} aria-hidden />
                    </IconButton>
                    <span className="cp-ui-doc-name">
                      <span className="txt">New desktop</span>
                    </span>
                  </header>
                ) : null}
                <div className="cp-ui-stage-launch">
                  <Launcher
                    ref={launcherRef}
                    host={host}
                    displays={displays.data ?? []}
                    displaysFresh={displays.fresh}
                    displaysLoading={displays.loading}
                    onEdit={openLauncher}
                    starting={starting}
                    onStart={(input) => void handleStart(input)}
                    error={startError}
                    onDismissError={() => setStartError(null)}
                  />
                </div>
              </>
            )}
          </section>
        ) : null}
      </div>
      {confirmDialog}
    </PageShell>
  )
}
