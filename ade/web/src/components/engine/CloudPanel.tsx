import {
  ArrowRight,
  CircleAlert,
  Cloud,
  ExternalLink,
  LogOut,
  Play,
  Plus,
} from '@iii-workers/icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { useActionSize } from '@/components/chat/ChatSheet'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { Tabs, TabsList, TabsTrigger } from '@/components/shadcn/tabs'
import { DotMatrix } from '@/components/ui/DotMatrix'
import { Select } from '@/components/ui/Select'
import { Skeleton } from '@/components/ui/Skeleton'
import {
  type CloudComputer,
  CloudError,
  type CloudSession,
  type CloudTeam,
  COMPUTER_NAME,
  type ComputerSize,
  type ComputerSizes,
  cloud,
  computerHost,
  computerSettling,
  computerSizes,
  computerStateLabel,
} from '@/lib/cloud'
import { switchEngine } from '@/lib/engine-switch'
import {
  displayAddress,
  type EngineChoice,
  loadSavedEngines,
  newEngineId,
  type SavedEngine,
  upsertSavedEngine,
} from '@/lib/engines'

// viewport: phone chrome — 44px actions and fields in the phone layout, where the
// dialog is a bottom sheet; see viewport-breakpoint-conformance.test.ts.

/** How often the panel reads the sign-in, and a computer that is settling. */
const POLL_MS = 2_000

/** The saved engine for `computer`, kept when it was added before. */
export function engineForComputer(
  teamId: string,
  computer: Pick<CloudComputer, 'id' | 'name' | 'engine_url'>,
): SavedEngine {
  const known = loadSavedEngines().find(
    (e) => e.cloud?.team === teamId && e.cloud.computer === computer.id,
  )
  if (known) return known
  return {
    id: newEngineId(),
    name: computer.name,
    url: computer.engine_url,
    cloud: { team: teamId, computer: computer.id },
    addedAt: Date.now(),
  }
}

function choiceOf(saved: SavedEngine): EngineChoice {
  return {
    id: saved.id,
    name: saved.name,
    address: displayAddress(saved.url),
    kind: 'cloud',
    home: false,
    saved,
  }
}

function errorText(error: unknown): string {
  return error instanceof CloudError
    ? error.text
    : 'Unable to reach iii Cloud. Try again.'
}

/**
 * iii Cloud in the Add engine dialog, as the iii app has it: sign in with
 * a code approved at the cloud, then open one of the team's computers (a
 * Linux machine with iii on it) as this tab's engine, or make a new one.
 * The session stays with this ADE's worker; the page never holds it.
 */
export function CloudPanel({ onDone }: { onDone: () => void }) {
  const actionSize = useActionSize()
  const [session, setSession] = useState<CloudSession | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const read = useCallback(async () => {
    try {
      setSession(await cloud.session())
      setError(null)
    } catch (e) {
      setError(errorText(e))
    }
  }, [])

  useEffect(() => {
    void read()
  }, [read])

  // While a code waits for its approval, read the session until it lands.
  const waiting = session?.pending && !session.pending.error
  useEffect(() => {
    if (!waiting) return
    const timer = window.setInterval(() => void read(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [waiting, read])

  const act = async (fn: () => Promise<CloudSession>) => {
    setBusy(true)
    setError(null)
    try {
      setSession(await fn())
    } catch (e) {
      setError(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  if (session === null) {
    return error ? (
      <PanelAlert message={error} onRetry={() => void read()} />
    ) : (
      <div className="flex items-center gap-2 py-6 text-sm text-ink-faint">
        <DotMatrix activity="thinking" />
        Loading your account
      </div>
    )
  }

  if (!session.signed_in) {
    const pending = session.pending
    if (pending && !pending.error) {
      const open = pending.verification_uri_complete ?? pending.verification_uri
      return (
        <div data-cloud-sign-in className="flex flex-col gap-4">
          <p className="text-sm text-ink-faint text-pretty">
            Enter this code on iii Cloud to sign in.
          </p>
          <p
            data-cloud-code
            className="font-mono text-2xl text-ink tabular-nums select-all"
          >
            {pending.user_code}
          </p>
          <p className="text-body text-ink-faint">
            {displayHost(pending.verification_uri)} · expires in{' '}
            {Math.max(1, Math.round(pending.expires_in / 60))} min
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              size={actionSize}
              className="max-sm:flex-1"
              onClick={() => window.open(open, '_blank', 'noopener')}
            >
              <ExternalLink aria-hidden className="size-4" />
              Open iii Cloud
            </Button>
            <Button
              type="button"
              variant="secondary"
              size={actionSize}
              disabled={busy}
              onClick={() => void act(cloud.cancelSignIn)}
            >
              Cancel
            </Button>
          </div>
          <div className="flex items-center gap-2 text-sm text-ink-faint">
            <DotMatrix activity="thinking" />
            Waiting for you to approve
          </div>
          {error ? <PanelAlert message={error} /> : null}
        </div>
      )
    }
    return (
      <div data-cloud-sign-in className="flex flex-col gap-4">
        <p className="text-sm text-ink-faint text-pretty">
          Use your iii Cloud computers as engines.
        </p>
        {pending?.error ? <PanelAlert message={pending.error} /> : null}
        {error ? <PanelAlert message={error} /> : null}
        <Button
          type="button"
          size={actionSize}
          className="self-start max-sm:self-stretch"
          disabled={busy}
          onClick={() => void act(cloud.signIn)}
        >
          <Cloud className="size-4" aria-hidden />
          {pending?.error ? 'Start again' : 'Sign in to iii Cloud'}
        </Button>
      </div>
    )
  }

  return (
    <div className="flex flex-col gap-4">
      {/* A sign-out that failed says so here; the list keeps its own. */}
      {error ? <PanelAlert message={error} /> : null}
      <SignedIn
        session={session}
        onSession={setSession}
        onSignOut={() => void act(cloud.signOut)}
        busy={busy}
        onDone={onDone}
      />
    </div>
  )
}

/** A team in the Account picker: your own account first, then shared teams. */
function accountOption(team: CloudTeam, session: CloudSession) {
  if (team.personal) {
    return {
      value: team.id,
      label: 'Personal account',
      description: session.user?.email,
    }
  }
  const role = team.role
    ? `${team.role.charAt(0).toUpperCase()}${team.role.slice(1)}`
    : null
  return {
    value: team.id,
    label: team.name,
    description: role ? `Team · ${role}` : 'Team',
  }
}

function displayHost(uri: string): string {
  try {
    const u = new URL(uri)
    return `${u.host}${u.pathname === '/' ? '' : u.pathname}`
  } catch {
    return uri
  }
}

function PanelAlert({
  message,
  onRetry,
}: {
  message: string
  onRetry?: () => void
}) {
  return (
    <div role="alert" className="flex flex-col gap-2 text-sm text-alert">
      <p className="flex items-start gap-2 text-pretty">
        <CircleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
        {message}
      </p>
      {onRetry ? (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="self-start"
          onClick={onRetry}
        >
          Try again
        </Button>
      ) : null}
    </div>
  )
}

function SignedIn({
  session,
  onSession,
  onSignOut,
  busy,
  onDone,
}: {
  session: CloudSession
  onSession: (s: CloudSession) => void
  onSignOut: () => void
  busy: boolean
  onDone: () => void
}) {
  const ids = useId()
  const actionSize = useActionSize()
  const touch = actionSize === 'touch'
  const teams = session.teams ?? []
  const teamId = session.team_id ?? teams[0]?.id ?? null
  const [computers, setComputers] = useState<CloudComputer[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [creating, setCreating] = useState(false)
  const [name, setName] = useState('')
  const [size, setSize] = useState<ComputerSize>('small')
  // The sizes this team may create, from iii Cloud; null while read.
  const [sizes, setSizes] = useState<ComputerSizes | null>(null)
  const [submitting, setSubmitting] = useState(false)
  // Late answers only count for the team still shown, while still shown.
  const shownTeam = useRef(teamId)
  shownTeam.current = teamId
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  const current = useCallback(
    (team: string) => mounted.current && shownTeam.current === team,
    [],
  )

  const list = useCallback(async () => {
    if (!teamId) return
    const asked = teamId
    try {
      const found = await cloud.computers(asked)
      if (!current(asked)) return
      setComputers(found)
      setError(null)
    } catch (e) {
      if (!current(asked)) return
      setError(errorText(e))
    }
  }, [teamId, current])

  useEffect(() => {
    setComputers(null)
    void list()
  }, [list])

  // Read when the form opens, per team: what a plan allows can change.
  useEffect(() => {
    if (!creating || !teamId) return
    const asked = teamId
    setSizes(null)
    computerSizes(asked).then(
      (found) => {
        if (!current(asked)) return
        setSizes(found)
        const open = found.sizes.filter((s) => s.available !== false)
        const pick =
          open.find((s) => s.size === found.default_size) ?? open[0] ?? null
        if (pick) setSize(pick.size)
      },
      (e) => {
        if (current(asked)) setError(errorText(e))
      },
    )
  }, [creating, teamId, current])
  const chosen = sizes?.sizes.find((s) => s.size === size)
  const blocked = sizes?.sizes.filter((s) => s.available === false) ?? []

  const settling = computers?.some((c) => computerSettling(c.state))
  useEffect(() => {
    if (!settling) return
    const timer = window.setInterval(() => void list(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [settling, list])

  const open = (c: CloudComputer, team = teamId) => {
    if (!team) return
    const saved = engineForComputer(team, c)
    upsertSavedEngine(saved)
    onDone()
    void switchEngine(choiceOf(saved), { start: c.state !== 'running' })
  }

  const create = async () => {
    if (!teamId) return
    const wanted = name.trim()
    if (!COMPUTER_NAME.test(wanted)) {
      setError('Use small letters, digits and single dashes, like my-dev.')
      return
    }
    const asked = teamId
    setSubmitting(true)
    setError(null)
    try {
      const made = await cloud.create(asked, wanted, size)
      // Panel gone or team changed: the computer is made, but opening it
      // now would switch engines behind the person's back.
      if (current(asked)) open(made, asked)
    } catch (e) {
      if (current(asked)) setError(errorText(e))
    } finally {
      if (mounted.current) setSubmitting(false)
    }
  }

  const who =
    session.user?.name || session.user?.github_login || session.user?.email
  return (
    <div data-cloud-computers className="flex flex-col gap-4">
      <div className="flex items-center justify-between gap-3 text-sm">
        <span className="min-w-0 truncate text-ink-faint">
          Signed in{who ? ` as ${who}` : ''}
        </span>
        <Button
          type="button"
          variant="quiet"
          size={touch ? 'touch' : 'sm'}
          disabled={busy}
          onClick={onSignOut}
        >
          <LogOut aria-hidden className="size-4" />
          Sign out
        </Button>
      </div>
      {teams.length > 1 ? (
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={`${ids}-account`}
            className="text-sm font-medium text-ink"
          >
            Account
          </label>
          <Select
            id={`${ids}-account`}
            value={teamId ?? undefined}
            sheetTitle="Account"
            onChange={async (next) => {
              try {
                const chosen = await cloud.chooseTeam(next)
                // Signed out meanwhile: this panel is gone, and so is the session.
                if (mounted.current) onSession(chosen)
              } catch (e) {
                if (mounted.current) setError(errorText(e))
              }
            }}
            options={[...teams]
              .sort((a, b) => Number(!!b.personal) - Number(!!a.personal))
              .map((t) => accountOption(t, session))}
            className="w-full"
          />
        </div>
      ) : null}
      {/* The section's label, and its main action beside it. */}
      <div className="flex min-h-control-md items-center justify-between gap-3">
        <span id={`${ids}-computers`} className="text-sm font-medium text-ink">
          Computers
        </span>
        {computers !== null && !creating ? (
          <Button
            type="button"
            size={touch ? 'touch' : 'sm'}
            onClick={() => setCreating(true)}
          >
            <Plus aria-hidden className="size-4" />
            New computer
          </Button>
        ) : null}
      </div>
      {computers === null && !error ? (
        <div className="flex items-center gap-2 text-sm text-ink-faint">
          <DotMatrix activity="thinking" />
          Loading computers
        </div>
      ) : null}
      {computers && computers.length === 0 && !creating ? (
        <p className="text-sm text-ink-faint">No computers yet.</p>
      ) : null}
      {computers && computers.length > 0 ? (
        <ul
          aria-labelledby={`${ids}-computers`}
          className="-mt-2 flex flex-col gap-1"
        >
          {computers.map((c) => {
            const canOpen = c.can?.open !== false
            const label =
              c.state === 'running'
                ? 'Open'
                : c.state === 'stopped' || c.state === 'failed'
                  ? 'Start and open'
                  : 'Open when ready'
            return (
              <li
                key={c.id}
                data-cloud-computer={c.id}
                className="flex min-h-11 items-center gap-3 rounded-md py-1.5"
              >
                <Cloud aria-hidden className="size-4 shrink-0 text-ink-faint" />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm text-ink max-sm:text-base">
                    {c.name}
                  </span>
                  <span className="truncate text-body text-ink-faint">
                    {computerStateLabel(c)} · {computerHost(c)}
                  </span>
                </span>
                <Button
                  type="button"
                  size={touch ? 'touch' : 'sm'}
                  // Secondary: New computer above is the one primary action.
                  variant="secondary"
                  disabled={!canOpen || c.state === 'stopping'}
                  onClick={() => open(c)}
                >
                  {c.state === 'running' ? (
                    <ArrowRight aria-hidden className="size-4" />
                  ) : (
                    <Play aria-hidden className="size-4" />
                  )}
                  {label}
                </Button>
              </li>
            )
          })}
        </ul>
      ) : null}
      {creating ? (
        // Not a <form>: this panel sits inside Add engine's form, and a
        // nested form submits natively (a GET that reloads the page) without
        // reaching React, so the computer was never created.
        <fieldset
          aria-label="New computer"
          className="flex min-w-0 flex-col gap-3"
        >
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor={`${ids}-computer`}
              className="text-sm font-medium text-ink"
            >
              Computer name
            </label>
            <Input
              className="max-sm:h-11"
              id={`${ids}-computer`}
              autoComplete="off"
              autoCapitalize="off"
              spellCheck={false}
              placeholder="my-dev"
              value={name}
              disabled={submitting}
              onChange={(e) => {
                setName(e.target.value)
                setError(null)
              }}
              onKeyDown={(e) => {
                if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
                // Enter here would submit Add engine's form.
                e.preventDefault()
                if (!submitting) void create()
              }}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <span id={`${ids}-size`} className="text-sm font-medium text-ink">
              Size
            </span>
            {/* Same track as Address / iii Cloud above. The sizes, and which
                this team may create, come from iii Cloud. */}
            {sizes === null ? (
              <Skeleton className="block h-control-md w-full" />
            ) : sizes.sizes.length > 3 ? (
              // More sizes than a track holds: a list, each with its CPU.
              <Select
                id={`${ids}-size-select`}
                aria-labelledby={`${ids}-size`}
                value={size}
                sheetTitle="Size"
                onChange={(next) => setSize(next)}
                disabled={submitting}
                options={sizes.sizes.map((option) => ({
                  value: option.size,
                  label: `${option.name} · ${option.memory_gib} GiB`,
                  description:
                    option.available === false
                      ? option.unavailable?.message
                      : option.cpu
                        ? `${option.cpu} vCPU`
                        : undefined,
                  disabled: option.available === false,
                }))}
                className="w-full"
              />
            ) : (
              <Tabs
                value={size}
                onValueChange={(next) => setSize(next as ComputerSize)}
              >
                <TabsList
                  variant="default"
                  aria-labelledby={`${ids}-size`}
                  className="w-full max-sm:group-data-horizontal/tabs:h-11"
                >
                  {sizes.sizes.map((option) => (
                    <TabsTrigger
                      key={option.size}
                      value={option.size}
                      disabled={submitting || option.available === false}
                    >
                      {option.name}
                      <span className="font-normal text-muted-foreground">
                        {option.memory_gib} GiB
                      </span>
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
            )}
            {blocked.map((option) => (
              <p key={option.size} className="text-body text-ink-faint">
                {option.name}:{' '}
                {option.unavailable?.message ?? 'Not on this plan.'}
                {option.unavailable?.fix ? ` ${option.unavailable.fix}` : ''}
              </p>
            ))}
          </div>
          <div className="flex gap-2">
            <Button
              type="button"
              size={actionSize}
              className="max-sm:flex-1"
              disabled={submitting || !chosen || chosen.available === false}
              onClick={() => void create()}
            >
              {submitting ? 'Creating' : 'Create and open'}
            </Button>
            <Button
              type="button"
              variant="secondary"
              size={actionSize}
              disabled={submitting}
              onClick={() => setCreating(false)}
            >
              Cancel
            </Button>
          </div>
        </fieldset>
      ) : null}
      {error ? (
        <PanelAlert message={error} onRetry={() => void list()} />
      ) : null}
    </div>
  )
}
