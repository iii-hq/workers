import { Ellipsis, Loader2 } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { NOT_NOW } from '@/lib/claude-accounts-words'
import { projectName } from '@/lib/conversation-import'
import { formatRelative } from '@/lib/relative-age'
import {
  askAboutTerminalSessions,
  continueTerminalSession,
  dismissTerminalSessions,
  type TerminalSession,
  useTerminalSessions,
} from '@/lib/terminal-sessions'
import { ProviderIcon } from './ProviderIcon'

const STOPPED =
  'You won’t be asked again. Turn it back on in Settings, under Chat.'
/** Long enough to read twice; after it the list has its room back. */
const STOPPED_MS = 12_000

/** What a session is about, then its folder and how long ago it began. */
function SessionLine({ session }: { session: TerminalSession }) {
  const now = useRelativeClock(session.startedAtMs)
  const age = formatRelative(session.startedAtMs, now)
  return (
    <div className="min-w-0 flex-1">
      <p className="truncate text-body text-ink pointer-coarse:text-base">
        {session.title}
      </p>
      <p
        className="truncate text-xs text-ink-faint pointer-coarse:text-body"
        title={session.cwd}
      >
        <span className="font-mono">
          {projectName(session.cwd) ?? session.cwd}
        </span>
        {session.startedAtMs > 0
          ? ` · ${age === 'now' ? age : `${age} ago`}`
          : null}
      </p>
    </div>
  )
}

function Card({
  title,
  menu,
  children,
}: {
  title: string
  menu?: ReactNode
  children: ReactNode
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div className="flex items-start gap-2">
        <ProviderIcon
          label="Claude Code"
          providerId="claude-code"
          className="mt-0.5 size-4 shrink-0"
        />
        <p className="min-w-0 flex-1 text-sm font-semibold text-balance text-ink pointer-coarse:text-base">
          {title}
        </p>
        {menu}
      </div>
      {children}
    </div>
  )
}

function Opening({
  size,
  label,
}: {
  size: 'xs' | 'sm' | 'touch'
  label: string
}) {
  return (
    <Button size={size} disabled>
      <Loader2 aria-hidden className="motion-safe:animate-spin" />
      {label}
    </Button>
  )
}

/**
 * The question itself: one session, several, the one being opened, or the one
 * that did not continue. Null with nothing to ask. `onOpened` shows the chat
 * that continues a session.
 */
function Question({
  narrow = false,
  onOpened,
  onStopped,
}: {
  /** On a phone: controls a thumb can hit. */
  narrow?: boolean
  onOpened: (sessionId: string) => void
  onStopped: () => void
}) {
  const { ask, sessions, continuing, failed } = useTerminalSessions()
  const size = narrow ? 'touch' : 'sm'
  const go = async (session: TerminalSession) => {
    const chat = await continueTerminalSession(session)
    if (chat) onOpened(chat)
  }
  if (!ask) return null
  if (failed) {
    return (
      <Card title="The session could not be continued">
        <SessionLine session={failed.session} />
        <p
          role="alert"
          className="text-xs text-ink-faint [overflow-wrap:anywhere]"
        >
          {failed.reason}
        </p>
        <div className="flex flex-wrap gap-2">
          <Button size={size} onClick={() => void go(failed.session)}>
            Try again
          </Button>
          <Button
            size={size}
            variant="ghost"
            onClick={() => void dismissTerminalSessions([failed.session.id])}
          >
            {NOT_NOW}
          </Button>
        </div>
      </Card>
    )
  }
  // The worker drops it from the list as soon as the chat has it, a moment
  // before the chat can be opened.
  const shown =
    continuing && !sessions.some((s) => s.id === continuing.id)
      ? [continuing, ...sessions]
      : sessions
  if (shown.length === 0) return null
  const menu = (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton
            label="More about this notice"
            size={narrow ? 'touch' : 'xs'}
            tooltip={false}
            className={narrow ? '-my-3 -mr-3' : '-mt-0.5'}
          >
            <Ellipsis aria-hidden />
          </IconButton>
        }
      />
      <DropdownMenuContent align="end" className="w-auto">
        <DropdownMenuItem
          onClick={() => {
            askAboutTerminalSessions(false).then(onStopped, () => undefined)
          }}
        >
          Stop asking about new sessions
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
  const notNow = (
    <Button
      size={size}
      variant="ghost"
      disabled={continuing !== null}
      onClick={() => void dismissTerminalSessions(shown.map((s) => s.id))}
    >
      {NOT_NOW}
    </Button>
  )
  const [only] = shown
  if (shown.length === 1 && only) {
    return (
      <Card title="Claude Code is open in a terminal" menu={menu}>
        <SessionLine session={only} />
        <div className="flex flex-wrap gap-2">
          {continuing ? (
            <Opening size={size} label="Opening the chat…" />
          ) : (
            <>
              <Button size={size} onClick={() => void go(only)}>
                Continue here
              </Button>
              {notNow}
            </>
          )}
        </div>
      </Card>
    )
  }
  return (
    <Card
      title={`${shown.length} Claude Code sessions are open in terminals`}
      menu={menu}
    >
      <ul className="flex max-h-56 flex-col gap-2 overflow-y-auto overscroll-contain">
        {shown.map((session) => (
          <li key={session.id} className="flex items-center gap-2">
            <SessionLine session={session} />
            {continuing?.id === session.id ? (
              <Opening size={narrow ? 'touch' : 'xs'} label="Opening…" />
            ) : (
              <Button
                size={narrow ? 'touch' : 'xs'}
                variant="secondary"
                aria-label={`Continue “${session.title}”`}
                disabled={continuing !== null}
                onClick={() => void go(session)}
              >
                Continue
              </Button>
            )}
          </li>
        ))}
      </ul>
      <div className="-ml-2.5 flex">{notNow}</div>
    </Card>
  )
}

/** Whether there is something to say in the notice. */
function useAsking(): number {
  const { ask, sessions, continuing, failed } = useTerminalSessions()
  if (!ask) return 0
  return Math.max(failed || continuing ? 1 : 0, sessions.length)
}

/**
 * Above the chat list's usage footer: a Claude Code session is open in a
 * terminal, and whether to go on with it in the chat. Asked once for each.
 */
export function TerminalSessionsNotice({
  narrow,
  onOpened,
}: {
  narrow?: boolean
  onOpened: (sessionId: string) => void
}) {
  const asking = useAsking()
  const [stopped, setStopped] = useState(false)
  useEffect(() => {
    if (!stopped) return
    const timer = setTimeout(() => setStopped(false), STOPPED_MS)
    return () => clearTimeout(timer)
  }, [stopped])
  if (asking === 0 && !stopped) return null
  return (
    <section
      aria-label="New Claude Code sessions"
      data-terminal-sessions=""
      className="shrink-0"
    >
      {stopped ? (
        <p
          role="status"
          className="px-1.5 text-xs text-ink-faint pointer-coarse:text-sm"
        >
          {STOPPED}
        </p>
      ) : (
        <div
          role="status"
          className="rounded-xl border border-edge bg-card px-3.5 py-3"
        >
          <Question
            narrow={narrow}
            onOpened={onOpened}
            onStopped={() => setStopped(true)}
          />
        </div>
      )}
    </section>
  )
}

/** The same question while the chat list is hidden: a marked button opens it. */
export function TerminalSessionsButton({
  side,
  onOpened,
}: {
  /** Where the question opens. */
  side: 'left' | 'right'
  onOpened: (sessionId: string) => void
}) {
  const asking = useAsking()
  const [open, setOpen] = useState(false)
  const popup = useRef<HTMLDivElement>(null)
  // The next session waits for its own click.
  if (asking === 0 && open) setOpen(false)
  if (asking === 0) return null
  const label =
    asking === 1
      ? 'Claude Code is open in a terminal'
      : `${asking} Claude Code sessions are open in terminals`
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <IconButton
            label={label}
            size="sm"
            tooltip={open ? false : label}
            tooltipSide={side}
            className="relative"
          >
            <ProviderIcon
              label="Claude Code"
              providerId="claude-code"
              className="size-4"
            />
            <span
              aria-hidden
              data-terminal-sessions-dot=""
              className="absolute top-0.5 right-0.5 size-2 rounded-full bg-accent-ink ring-2 ring-sidebar"
            />
          </IconButton>
        }
      />
      {/* The question itself, not its first button: the menu. */}
      <PopoverContent
        ref={popup}
        side={side}
        align="start"
        aria-label={label}
        initialFocus={popup}
      >
        <Question
          onOpened={(chat) => {
            setOpen(false)
            onOpened(chat)
          }}
          onStopped={() => setOpen(false)}
        />
      </PopoverContent>
    </Popover>
  )
}
