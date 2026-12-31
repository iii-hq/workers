import { CircleArrowUp, Download, LogIn } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import {
  ClaudeSignInDialog,
  type SignInTarget,
} from '@/components/chat/ClaudeSignInDialog'
import {
  type ClaudeAccountsGate,
  TMUX_WORKER,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import { refreshChatCapabilities } from '@/lib/chat-capabilities'
import { addWorkersWithProgress, readableError } from '@/lib/onboarding/api'
import type { SubscriptionChoice } from '@/lib/onboarding/plan'
import { Button } from './controls'

/** What the row says the sign-in from here needs. */
export function claudeSignInNote(gate: ClaudeAccountsGate): string | null {
  switch (gate) {
    case 'full':
      return 'Signs in on the computer running iii: open the link, paste the code back here.'
    case 'install':
      return 'Signing in from here needs the tmux worker, which holds Claude Code accounts.'
    case 'update':
      return 'Signing in from here needs a newer tmux worker.'
    default:
      return null
  }
}

/**
 * The Claude Code account sign-in, in the setup wizard: the same dialog the
 * model picker's Claude Code page opens, over the tmux worker that holds the
 * accounts (`tmux::accounts::login_start`, a link to open anywhere and the
 * page's code pasted back, so it works on a cloud computer too). Without
 * tmux the row adds it first; with an older one it says to update it. The
 * CLI commands beside it stay the other way in.
 */
export function ClaudeSignInRow({
  choice,
  disabled,
  onSignedIn,
}: {
  choice: SubscriptionChoice
  disabled: boolean
  /** The sign-in landed: setup waits for the provider's models. */
  onSignedIn: () => void
}) {
  const data = useClaudeAccounts()
  const { gate } = data
  const [target, setTarget] = useState<SignInTarget | null>(null)
  const [adding, setAdding] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** Add tmux was pressed: the dialog opens once the accounts can be read. */
  const wanted = useRef(false)
  const landed = useRef(false)

  const global = data.account(data.claude?.global)
  const begin = () => {
    landed.current = false
    setTarget({
      id: global?.id ?? data.claude?.global ?? 'default',
      name: global?.name ?? 'Claude Code',
      color: global?.color ?? 'blue',
      email: global?.email ?? null,
      again: global?.signedIn || global?.tokenExpired,
    })
  }

  useEffect(() => {
    if (!wanted.current || gate !== 'full' || data.claude === null) return
    wanted.current = false
    begin()
  })

  const addTmux = async () => {
    setAdding(true)
    setError(null)
    wanted.current = true
    try {
      await addWorkersWithProgress([TMUX_WORKER], ({ note: line }) =>
        setNote(line ?? null),
      )
      setNote('Reading the accounts…')
      await refreshChatCapabilities()
      setNote(null)
    } catch (err) {
      wanted.current = false
      setError(readableError(err))
      setNote(null)
    } finally {
      setAdding(false)
    }
  }

  // The CLI is not on the computer: the commands below say how to get it.
  if (!choice.tool?.installed || gate === 'none') return null
  const line = claudeSignInNote(gate)
  return (
    <div
      data-claude-sign-in-row={gate}
      className="flex flex-col gap-2 rounded-xl bg-card p-3 ring-1 ring-card-edge"
    >
      <div className="flex flex-wrap items-center gap-3">
        <p className="min-w-0 flex-1 font-sans text-body leading-relaxed text-ink-faint">
          {line}
        </p>
        {gate === 'full' ? (
          <Button
            size="sm"
            disabled={disabled || !data.capsLoaded}
            onClick={begin}
          >
            <LogIn aria-hidden />
            Sign in to Claude Code
          </Button>
        ) : gate === 'install' ? (
          <Button
            size="sm"
            disabled={disabled || adding}
            onClick={() => void addTmux()}
          >
            <Download aria-hidden />
            {adding ? 'Adding tmux…' : 'Add tmux and sign in'}
          </Button>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={disabled}
            onClick={() => {
              window.location.hash = '#/workers'
            }}
          >
            <CircleArrowUp aria-hidden />
            Update tmux
          </Button>
        )}
      </div>
      {note ? (
        <p role="status" className="font-sans text-xs text-ink-faint">
          {note}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="font-sans text-xs text-alert">
          {error}
        </p>
      ) : null}
      <ClaudeSignInDialog
        target={target}
        onOpenChange={(open) => {
          if (open) return
          setTarget(null)
          if (landed.current) {
            landed.current = false
            onSignedIn()
          }
        }}
        globalName={null}
        globalWeek={null}
        isGlobal
        onSignedIn={() => {
          landed.current = true
        }}
      />
    </div>
  )
}
