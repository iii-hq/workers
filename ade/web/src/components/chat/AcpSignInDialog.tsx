import {
  lazy,
  type RefObject,
  Suspense,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useVisualViewportFit } from '@/hooks/use-visual-viewport-fit'
import * as W from '@/lib/acp-sign-in-words'
import {
  type AcpSignInState,
  acpSignInIsOver,
  acpSignInStatus,
  cancelAcpSignIn,
  chooseAcpSignIn,
  listAcpAgents,
  startAcpSignIn,
} from '@/lib/backend/acp-sign-in'
import { copyTextToClipboard } from '@/lib/clipboard'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { mintId } from '@/lib/session-id'
import { cn } from '@/lib/utils'
import type { TerminalReader } from './AcpSignInTerminal'

function TerminalNotLoaded() {
  return (
    <p role="alert" className="text-sm text-alert">
      {W.TERMINAL_NOT_LOADED}
    </p>
  )
}

/* xterm and its css load only when a sign-in shows a terminal. */
const AcpSignInTerminal = lazy(() =>
  import('./AcpSignInTerminal').catch(() => ({ default: TerminalNotLoaded })),
)

/** Mounted inside the popup, so the ref is set when the hook reads it. */
function FitToViewport({ popup }: { popup: RefObject<HTMLElement | null> }) {
  useVisualViewportFit(popup)
  return null
}

type View =
  | { kind: 'starting' }
  | { kind: 'state'; s: AcpSignInState }
  /** The sign-in is gone; the agent's row says how it ended. */
  | { kind: 'over'; ready: boolean }
  | { kind: 'error'; message: string }

const ENDED: ReadonlySet<string> = new Set(['done', 'failed', 'cancelled'])
/** The last screen of the command stays through the check and a failure. */
const WITH_TERMINAL: ReadonlySet<string> = new Set([
  'terminal',
  'checking',
  'failed',
])
const WOKE = Symbol('woke')
const RETRY_MS = 1_000

/**
 * An ACP agent's own sign-in, run by acp-client: a choice of methods, then
 * a link with its code, the agent's own browser page or the agent's own
 * command in a terminal, then the check.
 * Closing only hides it: the sign-in goes on, and the state is read until
 * it ends, so its row turns ready also with the window closed. Opening
 * again (here or on another device) shows it. Cancel ends it, up to the
 * check: there the agent has signed in, and the check ends it.
 */
export function AcpSignInDialog({
  target,
  open,
  onOpenChange,
  onEnded,
}: {
  /** The agent to sign in to; a new object starts reading anew. */
  target: { agent: string; name: string }
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The sign-in ended, however: the agent's row needs reading again. */
  onEnded: (done: boolean) => void
}) {
  const [view, setView] = useState<View>({ kind: 'starting' })
  const [chosen, setChosen] = useState<string | null>(null)
  const [chooseError, setChooseError] = useState<string | null>(null)
  /** The text last copied, so a new code or link reads Copy again. */
  const [copied, setCopied] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const runRef = useRef(0)
  const currentRef = useRef<AcpSignInState | null>(null)
  /** Ends the current wait at once, so the loop asks again. */
  const wakeRef = useRef<(() => void) | null>(null)
  /** A cancel on its way: a start before it ends would get the old one back. */
  const cancellingRef = useRef<Promise<unknown> | null>(null)
  const onEndedRef = useRef(onEnded)
  onEndedRef.current = onEnded
  /** The sign-in whose end was told, so a later answer does not tell it again. */
  const toldRef = useRef<string | null>(null)
  /** The terminal view's reader, while it shows. */
  const readerRef = useRef<TerminalReader | null>(null)
  /** The run whose loop is reading now; 0 when none is. */
  const readingRef = useRef(0)
  /** Where F6 and the first focus go while the terminal shows. */
  const leaveRef = useRef<HTMLButtonElement>(null)
  const popupRef = useRef<HTMLDivElement>(null)
  /** This window, as a terminal's `owner` names it: new with each sign-in it reads. */
  const [me, setMe] = useState('')
  /** The sign-in this window saw before its terminal: all its output is new. */
  const [begun, setBegun] = useState<string | null>(null)
  const touch = !useMediaQuery(DESKTOP_POINTER_QUERY)
  const ids = useId()

  const show = (run: number, next: AcpSignInState) => {
    const current = currentRef.current
    if (run !== runRef.current) return
    // Answers to different calls can cross: only a newer one counts.
    if (current && (current.id !== next.id || next.version <= current.version))
      return
    currentRef.current = next
    setView({ kind: 'state', s: next })
    if (next.state !== 'terminal') setBegun(next.id)
    if (ENDED.has(next.state) && toldRef.current !== next.id) {
      toldRef.current = next.id
      onEndedRef.current(next.state === 'done')
    }
    wakeRef.current?.()
  }

  const wait = <T,>(promise: Promise<T>) =>
    new Promise<T | typeof WOKE>((resolve, reject) => {
      wakeRef.current = () => resolve(WOKE)
      promise.then(resolve, reject)
    })

  const begin = async (agent: string) => {
    const run = ++runRef.current
    const live = () => run === runRef.current
    const owner = mintId('')
    wakeRef.current?.()
    currentRef.current = null
    setMe(owner)
    setView({ kind: 'starting' })
    setChosen(null)
    setBegun(null)
    setChooseError(null)
    setCopied(null)
    setBusy(false)
    await cancellingRef.current
    if (!live()) return
    try {
      show(run, await startAcpSignIn(agent, owner))
    } catch (err) {
      if (live()) setView({ kind: 'error', message: errText(err) })
      return
    }
    await follow(run, agent)
  }

  /** Output does not move the version: it is read from any answer. */
  const feed = (next: AcpSignInState) => {
    const { output, cols, rows, owner } = next
    if (output && cols !== null && rows !== null)
      readerRef.current?.take(output, { cols, rows, owner })
  }

  /** Reads the current sign-in until it ends, or a newer run starts. */
  const follow = async (run: number, agent: string) => {
    const live = () => run === runRef.current
    readingRef.current = run
    try {
      while (live()) {
        const current = currentRef.current as AcpSignInState | null
        if (!current || ENDED.has(current.state)) return
        try {
          // Without a view (closed, or still loading) no output is asked for.
          const next = await wait(
            acpSignInStatus(
              current.id,
              current.version,
              readerRef.current?.offset() ?? null,
            ),
          )
          if (next === WOKE || !live()) continue
          feed(next)
          show(run, next)
        } catch (err) {
          if (!live()) return
          if (acpSignInIsOver(err)) {
            const ready = await listAcpAgents().then(
              (rows) =>
                rows.some((r) => r.agent === agent && r.state === 'ready'),
              () => false,
            )
            if (!live()) return
            setView({ kind: 'over', ready })
            toldRef.current = current.id
            onEndedRef.current(ready)
            return
          }
          await wait(new Promise((resolve) => setTimeout(resolve, RETRY_MS)))
        }
      }
    } finally {
      if (readingRef.current === run) readingRef.current = 0
    }
  }

  const onReader = (reader: TerminalReader | null) => {
    readerRef.current = reader
    if (!reader) return
    // The loop asks again with the reader's position.
    if (readingRef.current === runRef.current) {
      wakeRef.current?.()
      return
    }
    void readEnded(reader)
  }

  /** The output of a sign-in that ended before its view loaded. */
  const readEnded = async (reader: TerminalReader) => {
    const run = runRef.current
    const id = currentRef.current?.id
    const mine = () => run === runRef.current && readerRef.current === reader
    while (id && mine()) {
      try {
        // Version 0: answered at once, with all the output kept.
        const next = await acpSignInStatus(id, 0, 0)
        if (mine()) feed(next)
        return
      } catch (err) {
        if (acpSignInIsOver(err)) return
        await new Promise((resolve) => setTimeout(resolve, RETRY_MS))
      }
    }
  }

  // biome-ignore lint/correctness/useExhaustiveDependencies: one loop per Sign in
  useEffect(() => {
    void begin(target.agent)
    return () => {
      runRef.current++
      wakeRef.current?.()
    }
  }, [target])

  // An answer sent to a sleeping phone or over a dropped connection is lost.
  useEffect(() => {
    let gone = false
    let off = () => {}
    let last: string | null = null
    void getIiiClient()
      .then((client) => {
        if (gone) return
        off = client.addConnectionStateListener((state) => {
          if (state === 'connected' && last !== null && last !== 'connected')
            wakeRef.current?.()
          last = state
        })
      })
      .catch(() => undefined)
    const onVisible = () => {
      if (document.visibilityState === 'visible') wakeRef.current?.()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      gone = true
      off()
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])

  const { agent, name } = target
  const s = view.kind === 'state' ? view.s : null
  const phase =
    view.kind === 'state'
      ? view.s.state
      : view.kind === 'over'
        ? view.ready
          ? 'done'
          : 'over'
        : view.kind

  const close = () => onOpenChange(false)

  const cancel = () => {
    if (s) cancellingRef.current = cancelAcpSignIn(s.id).catch(() => undefined)
    close()
  }

  const choose = async (current: AcpSignInState, method: string) => {
    const run = runRef.current
    setBusy(true)
    setChooseError(null)
    try {
      show(run, await chooseAcpSignIn(current.id, method, me))
    } catch (err) {
      if (run === runRef.current) setChooseError(errText(err))
    } finally {
      if (run === runRef.current) setBusy(false)
    }
  }

  const anotherWay = async (current: AcpSignInState) => {
    // Stop reading first, so the cancel does not show as the end.
    const run = ++runRef.current
    wakeRef.current?.()
    setBusy(true)
    // A failed cancel starts anyway: `start` gives the running sign-in back.
    const cancelling = cancelAcpSignIn(current.id).catch(() => null)
    cancellingRef.current = cancelling
    const ended = await cancelling
    if (run !== runRef.current) return
    // Cancel pressed meanwhile replaced it: no new sign-in.
    const restart = cancellingRef.current === cancelling
    if (restart && (!ended || ended.state === 'cancelled')) {
      void begin(agent)
      return
    }
    // It may have ended otherwise meanwhile (signed in, or failed), or the
    // cancel failed after Cancel: read on, so its end is still told.
    if (ended) show(run, ended)
    // The loop stops at an end without asking, and the output it dropped
    // when woken would be lost.
    const reader = readerRef.current
    if (ended && reader && ENDED.has(ended.state)) void readEnded(reader)
    void follow(run, agent)
  }

  const copy = (text: string) => {
    void copyTextToClipboard(text).then((ok) => {
      if (ok) setCopied(text)
    })
  }

  const again = (
    <div className="flex items-center justify-end gap-2">
      <Button size="lg" variant="secondary" onClick={close}>
        {W.CLOSE}
      </Button>
      <Button ref={leaveRef} size="lg" onClick={() => void begin(agent)}>
        {W.TRY_AGAIN}
      </Button>
    </div>
  )

  const method = s ? (chosen ?? s.methods[0]?.id ?? null) : null
  const terminal =
    s && s.cols !== null && s.rows !== null && WITH_TERMINAL.has(s.state)
      ? { id: s.id, cols: s.cols, rows: s.rows, owner: s.owner }
      : null
  // On touch the window fills the screen, so it can follow the keyboard.
  const fill = touch && terminal !== null

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <FormDialogContent
        ref={popupRef}
        data-acp-sign-in={agent}
        // Not the terminal's hidden field: it would keep Escape from the window.
        initialFocus={terminal ? leaveRef : undefined}
        variant={fill ? 'screen' : 'default'}
        className={
          fill
            ? undefined
            : terminal
              ? 'w-[min(46rem,calc(100vw-2rem))] [--dialog-max-width:46rem]'
              : 'w-[min(30rem,calc(100vw-2rem))] [--dialog-max-width:30rem]'
        }
      >
        {fill ? <FitToViewport popup={popupRef} /> : null}
        <div
          className={cn(
            'flex flex-col gap-4 overflow-y-auto p-5',
            fill
              ? // A field scrolled into view keeps the row of keys under it in view.
                'min-h-0 flex-1 scroll-pb-12'
              : 'max-h-[min(40rem,calc(100dvh-2rem))]',
          )}
        >
          {/* The title alone says how it ended: a screen reader hears it change. */}
          <div aria-live="polite" className="flex flex-col gap-1 pr-8">
            <FormDialogTitle>
              {phase === 'done'
                ? W.signedIn(name)
                : phase === 'failed' || phase === 'error'
                  ? W.failed(name)
                  : phase === 'cancelled'
                    ? W.CANCELLED
                    : W.title(name)}
            </FormDialogTitle>
            {phase === 'choose' ? (
              <FormDialogDescription id={`${ids}-choose`}>
                {W.CHOOSE}
              </FormDialogDescription>
            ) : null}
          </div>

          {phase === 'starting' ? (
            <p role="status" className="text-sm text-ink-faint">
              {W.starting(name)}
            </p>
          ) : null}

          {s && phase === 'choose' ? (
            <>
              {s.methods.length > 1 ? (
                <RadioGroup
                  aria-labelledby={`${ids}-choose`}
                  value={method}
                  onValueChange={(value) => setChosen(String(value))}
                >
                  {s.methods.map((m) => (
                    <div key={m.id} className="flex items-start gap-2.5">
                      <RadioGroupItem
                        id={`${ids}-${m.id}`}
                        value={m.id}
                        className="mt-0.5"
                      />
                      <label
                        htmlFor={`${ids}-${m.id}`}
                        className="flex flex-col gap-0.5"
                      >
                        <span className="text-sm text-ink">{m.name}</span>
                        {m.description ? (
                          <span className="text-xs text-ink-faint">
                            {m.description}
                          </span>
                        ) : null}
                      </label>
                    </div>
                  ))}
                </RadioGroup>
              ) : s.methods[0] ? (
                <div className="flex flex-col gap-0.5">
                  <span className="text-sm text-ink">{s.methods[0].name}</span>
                  {s.methods[0].description ? (
                    <span className="text-xs text-ink-faint">
                      {s.methods[0].description}
                    </span>
                  ) : null}
                </div>
              ) : null}
              {chooseError ? (
                <p role="alert" className="text-xs text-alert">
                  {chooseError}
                </p>
              ) : null}
            </>
          ) : null}

          {s && phase === 'waiting' ? (
            <div className="flex flex-col gap-3">
              {s.message ? (
                <p className="text-sm break-words whitespace-pre-line text-ink">
                  {s.message}
                </p>
              ) : null}
              {s.code ? (
                <div className="flex items-center justify-between gap-3 rounded-md border border-edge bg-panel-raised py-1.5 pr-1.5 pl-4">
                  <span className="select-all font-mono text-lg font-semibold tracking-widest text-ink">
                    {s.code}
                  </span>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => copy(s.code ?? '')}
                  >
                    {copied === s.code ? W.COPIED : W.COPY}
                  </Button>
                </div>
              ) : null}
              {s.url ? (
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    size="sm"
                    nativeButton={false}
                    render={
                      <a
                        href={s.url.href}
                        target="_blank"
                        rel="noopener noreferrer"
                      />
                    }
                  >
                    {W.open(s.url.host)}
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => copy(s.url?.href ?? '')}
                  >
                    {copied === s.url.href ? W.LINK_COPIED : W.COPY_LINK}
                  </Button>
                </div>
              ) : null}
              <p role="status" className="text-sm text-ink-faint">
                {s.url ? W.WAITING_LINK : W.waiting(name, s.noDisplay)}
              </p>
              <p className="text-xs text-ink-faint">{W.CLOSE_GOES_ON}</p>
            </div>
          ) : null}

          {terminal ? (
            <>
              {phase === 'terminal' ? (
                <p className="text-sm text-ink">{W.finishInCommand(name)}</p>
              ) : null}
              {/* Never shorter than what it holds: the keys stay clear of the buttons. */}
              <div
                className={cn(
                  'flex min-h-fit flex-col',
                  fill ? 'flex-1' : 'h-[min(24rem,50dvh)]',
                )}
              >
                <Suspense
                  fallback={
                    <p role="status" className="text-sm text-ink-faint">
                      {W.starting(name)}
                    </p>
                  }
                >
                  <AcpSignInTerminal
                    key={terminal.id}
                    id={terminal.id}
                    name={name}
                    cols={terminal.cols}
                    rows={terminal.rows}
                    me={me}
                    owner={terminal.owner}
                    live={phase === 'terminal'}
                    first={phase === 'terminal' && begun === terminal.id}
                    onReader={onReader}
                    onLeave={() => leaveRef.current?.focus()}
                  />
                </Suspense>
              </div>
              {phase === 'terminal' ? (
                <p className="text-xs text-ink-faint">{W.CLOSE_GOES_ON}</p>
              ) : null}
            </>
          ) : null}

          {phase === 'checking' ? (
            <p role="status" className="text-sm text-ink-faint">
              {W.checking(name)}
            </p>
          ) : null}

          {s &&
          (phase === 'starting' ||
            phase === 'choose' ||
            phase === 'waiting' ||
            phase === 'terminal' ||
            phase === 'checking') ? (
            <div className="flex items-center justify-end gap-2">
              {(phase === 'waiting' || phase === 'terminal') && s.otherWays ? (
                <Button
                  size="lg"
                  variant="secondary"
                  className="mr-auto"
                  disabled={busy}
                  focusableWhenDisabled
                  onClick={() => void anotherWay(s)}
                >
                  {W.OTHER_WAY}
                </Button>
              ) : null}
              {/* In the check the agent has signed in: too late to cancel. */}
              {phase === 'checking' ? (
                <Button
                  ref={leaveRef}
                  size="lg"
                  variant="secondary"
                  onClick={close}
                >
                  {W.CLOSE}
                </Button>
              ) : (
                <Button
                  ref={leaveRef}
                  size="lg"
                  variant="secondary"
                  onClick={cancel}
                >
                  {W.CANCEL}
                </Button>
              )}
              {phase === 'choose' && method ? (
                <Button
                  size="lg"
                  disabled={busy}
                  focusableWhenDisabled
                  onClick={() => void choose(s, method)}
                >
                  {W.CONTINUE}
                </Button>
              ) : null}
            </div>
          ) : null}

          {phase === 'done' ? (
            <div className="flex items-center justify-end gap-2">
              <Button size="lg" onClick={close}>
                {W.DONE}
              </Button>
            </div>
          ) : null}

          {phase === 'failed' && s?.message ? (
            <p role="alert" className="text-sm text-alert">
              {s.message}
            </p>
          ) : null}
          {view.kind === 'error' ? (
            <p role="alert" className="text-sm text-alert">
              {view.message}
            </p>
          ) : null}
          {phase === 'over' ? (
            <p role="status" className="text-sm text-ink-faint">
              {W.OVER}
            </p>
          ) : null}
          {phase === 'failed' ||
          phase === 'error' ||
          phase === 'cancelled' ||
          phase === 'over'
            ? again
            : null}
        </div>
      </FormDialogContent>
    </Dialog>
  )
}
