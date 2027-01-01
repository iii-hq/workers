import {
  CircleAlert,
  CircleStop,
  LoaderCircle,
  PackageOpen,
  Sparkles,
} from '@iii-workers/icons'
import { type ReactNode, useContext } from 'react'
import { Button } from '@/components/ui/Button'
import { CommandCard } from '@/components/ui/CommandCard'
import { Wordmark } from '@/components/ui/Wordmark'
import type { HarnessAction } from '@/hooks/use-harness-status'
import { harnessEntry } from '@/lib/harnesses'
import { cn } from '@/lib/utils'
import type { WorktreePickerOptions } from './DirectoryPicker'
import { HarnessMark } from './HarnessMark'
import { ReplyHarnessContext } from './reply-harness'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/**
 * The chat empty state, as a small set of presentational variants:
 *
 *   - `ready`           — harness present + a model available (the hero copy)
 *   - `no-provider`     — harness present, no model configured -> configure CTA
 *   - `no-harness`      — harness worker missing -> install CTA + cli hint
 *   - `harness-stopped` — harness declared in compose but not running ->
 *  start / update-and-start CTAs + cli hint (an add
 *  would change nothing here)
 *   - `installing`      — the compose action (`action`) in flight -> live console
 *   - `install-failed`  — that action failed -> console + retry
 *
 * `MessageList` derives the variant from `ConversationsContext` (harness
 * presence + model catalog) and passes the callbacks. The ready state loads
 * agent profiles from Directory unless a deterministic catalog is supplied by a
 * story or test.
 */

export type EmptyStateVariant =
  | 'ready'
  | 'no-provider'
  | 'no-harness'
  | 'harness-stopped'
  | 'installing'
  | 'install-failed'

export interface EmptyStateProps {
  variant: EmptyStateVariant
  density?: 'route' | 'dock'
  /** Surfaced under the console when an action fails. */
  errorMessage?: string | null
  /**
   * Which compose action `installing` / `install-failed` shows: an add
   * (default), a start, or an update-and-start.
   */
  action?: HarnessAction
  /** `no-harness` primary CTA. */
  onInstallHarness?: () => void
  /** `harness-stopped` primary CTA. */
  onStartHarness?: () => void
  /** `harness-stopped` secondary CTA. */
  onUpdateHarness?: () => void
  /** `install-failed` retry CTA (repeats `action`). */
  onRetryInstall?: () => void
  /** `installing`: what the action waits on now, when it is not its own command. */
  installNote?: string | null
  /** `no-provider` CTA (opens the model/provider picker). */
  onConfigureProvider?: () => void
  /** `ready` project context and shared directory-picker behavior. */
  workingDir?: string | null
  onWorkingDirChange?: (next: string) => void
  workingDirError?: string | null
  defaultWorkingDir?: string | null
  worktreePicker?: WorktreePickerOptions
}

const HARNESS_INSTALL_COMMAND = 'iii call compose::add worker=harness'
const HARNESS_START_COMMAND = 'iii call compose::up container=harness'
const HARNESS_UPDATE_COMMAND = 'iii call compose::update worker=harness'

/** Copy for each compose action's console, running and failed. */
const ACTION_COPY: Record<
  HarnessAction,
  {
    command: string
    running: { heading: string; body: string; line: string }
    failed: { heading: string; body: string; line: string; retry: string }
  }
> = {
  add: {
    command: HARNESS_INSTALL_COMMAND,
    running: {
      heading: 'Installing harness…',
      body: 'Adding the harness worker. This runs the same command as the CLI, shown below.',
      line: '· adding harness to the compose project…',
    },
    failed: {
      heading: 'Harness install failed',
      body: "Compose couldn't finish adding the harness. Retry here, or run the command below in your terminal.",
      line: '× compose::add did not finish',
      retry: 'Retry install',
    },
  },
  start: {
    command: HARNESS_START_COMMAND,
    running: {
      heading: 'Starting harness…',
      body: 'Starting the harness container. This runs the same command as the CLI, shown below.',
      line: '· starting the harness container…',
    },
    failed: {
      heading: "Harness didn't start",
      body: "Compose couldn't start the harness container. Retry here, or run the command below in your terminal.",
      line: '× compose::up did not finish',
      retry: 'Retry start',
    },
  },
  update: {
    command: HARNESS_UPDATE_COMMAND,
    running: {
      heading: 'Updating harness…',
      body: 'Updating the harness worker to the latest release, then starting it. This runs the same command as the CLI, shown below.',
      line: '· updating harness, then starting it…',
    },
    failed: {
      heading: 'Harness update failed',
      body: "Compose couldn't finish updating the harness. Retry here, or run the command below in your terminal.",
      line: '× compose::update did not finish',
      retry: 'Retry update',
    },
  },
}

const BODY_CLASS =
  'max-w-md text-pretty font-inter text-base leading-5.5 text-ink-faint sm:text-sm sm:leading-relaxed'

export function EmptyState({
  variant,
  density = 'route',
  errorMessage,
  action = 'add',
  onInstallHarness,
  onStartHarness,
  onUpdateHarness,
  onRetryInstall,
  installNote,
  onConfigureProvider,
}: EmptyStateProps) {
  const ready = variant === 'ready'
  return (
    <div
      className={cn(
        'flex min-h-0 flex-1 justify-center overflow-y-auto',
        ready && 'chat-welcome-heading',
        ready
          ? 'px-6'
          : density === 'dock'
            ? 'px-6 @2xl:px-4'
            : 'px-6 @5xl:px-9',
      )}
    >
      <div
        className={cn(
          'my-auto flex w-full flex-col py-6 short:py-3',
          ready
            ? 'max-w-170 items-center gap-5 text-center'
            : 'max-w-130 gap-4',
        )}
      >
        {ready ? <ReadyBody /> : null}
        {variant === 'no-provider' ? (
          <MissingBody
            icon={<Sparkles />}
            title="Connect a model"
            actions={
              <Button
                variant="primary"
                size="lg"
                className="max-sm:h-12"
                onClick={onConfigureProvider}
              >
                Set up a model
              </Button>
            }
          >
            The harness is running, but no model is connected yet. Setup finds
            Claude Code, Codex or an API key already on this machine and
            connects it in a couple of clicks.
          </MissingBody>
        ) : null}
        {variant === 'no-harness' ? (
          <MissingBody
            icon={<PackageOpen />}
            title="Install the harness worker"
            actions={
              <Button
                variant="primary"
                size="lg"
                className="max-sm:h-12"
                onClick={onInstallHarness}
              >
                Add harness
              </Button>
            }
            command={HARNESS_INSTALL_COMMAND}
          >
            Chat runs on the <span className="text-ink">harness</span> worker,
            which isn't connected yet. Add it to start a chat.
          </MissingBody>
        ) : null}
        {/* The harness is in the compose file but its container is down.
            Adding it again would change nothing, so the choices are a start
            as declared, or an update to the latest release and a start. */}
        {variant === 'harness-stopped' ? (
          <MissingBody
            icon={<CircleStop />}
            title="Start the harness worker"
            actions={
              <>
                <Button
                  variant="primary"
                  size="lg"
                  className="max-sm:h-12"
                  onClick={onStartHarness}
                >
                  Start harness
                </Button>
                <Button
                  variant="secondary"
                  size="lg"
                  className="max-sm:h-12"
                  onClick={onUpdateHarness}
                >
                  Update and start harness
                </Button>
              </>
            }
            command={HARNESS_START_COMMAND}
          >
            Chat runs on the <span className="text-ink">harness</span> worker.
            It is in this project's compose file but isn't running. Start it to
            chat, or update it to the latest release first.
          </MissingBody>
        ) : null}
        {variant === 'installing' ? (
          <RunningBody action={action} note={installNote} />
        ) : null}
        {variant === 'install-failed' ? (
          <FailedBody
            action={action}
            errorMessage={errorMessage}
            onRetry={onRetryInstall}
          />
        ) : null}
      </div>
    </div>
  )
}

/* ---------------- ready (welcome hero) ---------------- */

function ReadyBody() {
  return (
    <>
      <WelcomeMark />
      <div className="flex max-w-full flex-col items-center gap-3">
        <h1 className="text-balance font-inter text-2xl font-normal leading-7.5 tracking-tight text-ink @2xl:text-3xl">
          What would you like to build?
        </h1>
        {/* Phones drop the subline: the heading and starters say enough. */}
        <p className={cn(BODY_CLASS, 'hidden sm:block')}>
          Explore your project, fix an issue, or start something new.
        </p>
      </div>
    </>
  )
}

/** What will run this chat: iii's own mark at rest, any other harness's logo. */
function WelcomeMark() {
  const reply = useContext(ReplyHarnessContext)
  if (!reply || reply.id === 'iii') {
    return (
      <Wordmark
        appearance="inset"
        className="size-10 fill-ink-faint/60 short:hidden"
      />
    )
  }
  return (
    <HarnessMark
      harness={harnessEntry(reply.catalog, reply.id)}
      className="size-10 short:hidden"
    />
  )
}

/* ---------------- what is missing before a chat can start ---------------- */

/**
 * One thing missing, said in one shape: what it is, why it matters, the
 * button that settles it, and the same thing for a terminal.
 */
function MissingBody({
  icon,
  title,
  children,
  detail,
  actions,
  command,
}: {
  icon: ReactNode
  title: string
  children: ReactNode
  /** Between the words and the buttons: what the engine answered. */
  detail?: ReactNode
  actions?: ReactNode
  command?: string
}) {
  return (
    <>
      <span
        aria-hidden
        className="flex text-ink-faint [&_svg]:size-7 [&_svg]:shrink-0"
      >
        {icon}
      </span>
      <div className="flex flex-col gap-2">
        <h1 className="text-balance font-inter text-xl font-semibold leading-7 tracking-tight text-ink">
          {title}
        </h1>
        <p className={BODY_CLASS}>{children}</p>
      </div>
      {detail}
      {actions ? (
        <div className="flex flex-col gap-2 pt-1 sm:flex-row sm:flex-wrap">
          {actions}
        </div>
      ) : null}
      {command ? (
        <div className="flex flex-col gap-2 pt-1">
          <span className="font-inter text-sm text-ink-faint sm:text-body">
            Prefer the terminal? Run:
          </span>
          <CommandCard command={command} />
        </div>
      ) : null}
    </>
  )
}

/** A compose action in flight: the same command as the CLI, and its one line. */
function RunningBody({
  action,
  note,
}: {
  action: HarnessAction
  /** What the action waits on now (the Compose daemon registering), if anything. */
  note?: string | null
}) {
  const copy = ACTION_COPY[action]
  return (
    <MissingBody
      icon={
        <LoaderCircle className="animate-spin motion-reduce:animate-none" />
      }
      title={copy.running.heading}
      detail={
        <CommandCard command={copy.command}>
          <span role="status" className="text-ink-faint">
            {note ? `· ${note.toLowerCase()}…` : copy.running.line}
          </span>
        </CommandCard>
      }
    >
      {copy.running.body}
    </MissingBody>
  )
}

function FailedBody({
  action,
  errorMessage,
  onRetry,
}: {
  action: HarnessAction
  errorMessage?: string | null
  onRetry?: () => void
}) {
  const copy = ACTION_COPY[action]
  return (
    <MissingBody
      icon={<CircleAlert className="text-alert" />}
      title={copy.failed.heading}
      detail={
        <p
          data-keep-mono
          className="rounded-md border border-edge bg-card px-3 py-2.5 font-mono text-body leading-5 wrap-anywhere text-alert"
        >
          {errorMessage ? `× ${errorMessage}` : copy.failed.line}
        </p>
      }
      actions={
        <Button
          variant="primary"
          size="lg"
          className="max-sm:h-12"
          onClick={onRetry}
        >
          {copy.failed.retry}
        </Button>
      }
      command={copy.command}
    >
      {copy.failed.body}
    </MissingBody>
  )
}
