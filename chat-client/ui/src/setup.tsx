/** Everything before the chat can be used on this machine, one question at a time. */

import { Button, Card, Checkbox, Input, ListItem, Skeleton, StatusPanel } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import {
  Check,
  CircleAlert,
  Copy,
  Download,
  KeyRound,
  Laptop,
  type LucideIcon,
  MessagesSquare,
  RotateCcw,
  Server as ServerIcon,
  ShieldOff,
  TriangleAlert,
  Users,
} from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { Found, FoundTeam, Status } from './api'
import { ActButton, Tile } from './bits'
import { Field } from './dialogs'
import { ADDRESS, Server } from './invites'
import type { ChatModel } from './model'
import { needsSignIn, say } from './say'
import { forAnybody, hostOf, isAddress } from './team'
import { save } from './transfer'

function Step({ icon: Icon, title, children }: { icon: LucideIcon; title: string; children: ReactNode }) {
  return (
    <div className="tc-step">
      <div className="tc-step__inner">
        <Tile size="lg">
          <Icon size={18} />
        </Tile>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  )
}

function useRun() {
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const run = async (key: string, what: () => Promise<unknown>) => {
    if (busy) return
    setBusy(key)
    setError(null)
    try {
      await what()
    } catch (e) {
      setError(say(e))
    } finally {
      setBusy(null)
    }
  }
  const problem = error ? (
    <p className="tc-form__error" role="alert">
      {error}
    </p>
  ) : null
  return { busy, run, problem }
}

export function RecoveryCode({ code, onDone, onLater }: { code: string; onDone: () => unknown; onLater?: () => void }) {
  const [safe, setSafe] = useState(false)
  const [copied, setCopied] = useState(false)
  return (
    <Card className="tc-recovery">
      <p className="tc-code">{code}</p>
      <div className="tc-panel__actions">
        <Button
          onClick={async () => {
            if (await copyText(code)) setCopied(true)
          }}
          size="sm"
          variant="secondary"
        >
          {copied ? <Check size={16} /> : <Copy size={16} />} {copied ? 'Copied' : 'Copy'}
        </Button>
        <Button
          onClick={() =>
            save(
              new Blob([
                `Team chat recovery code\n\n${code}\n\nIt opens your chat, private messages included, on a new machine when you have no other left.\nKeep it where you keep your passwords.\n`,
              ]),
              'team-chat-recovery-code.txt',
            )
          }
          size="sm"
          variant="secondary"
        >
          <Download size={16} /> Download
        </Button>
      </div>
      <Checkbox
        checked={safe}
        label="I saved it where I keep my passwords"
        onChange={(e) => setSafe(e.target.checked)}
      />
      <div className="tc-panel__actions">
        <ActButton disabled={!safe} onAct={onDone} variant="primary">
          Done
        </ActButton>
        {onLater ? (
          <Button onClick={onLater} variant="secondary">
            Do it later
          </Button>
        ) : null}
      </div>
    </Card>
  )
}

export function Setup({
  model,
  status,
  recovery,
  visible,
  onSignIn,
  onBack,
}: {
  model: ChatModel
  status: Status
  recovery: string | null
  visible: boolean
  onSignIn: () => void
  /** To the open channels, which this machine may read before it is let in. */
  onBack?: () => void
}) {
  const { busy, run, problem } = useRun()
  if (recovery) {
    return (
      <Step icon={KeyRound} title="Save your recovery code">
        <p>
          Your private messages are locked for your machines, and nobody else can open them, not even the team's server.
          If you lose all your machines, this code is the only way back to them. Once you press Done it is not shown
          again; you can always make a new one.
        </p>
        <RecoveryCode
          code={recovery}
          onDone={() => run('kept', () => model.keptRecovery())}
          onLater={() => model.postponeRecovery()}
        />
        {problem}
      </Step>
    )
  }
  const team = status.team?.host ? `${status.team.host}'s team` : 'your team'
  switch (status.stage) {
    case 'no_team':
      return <Join model={model} onSignIn={onSignIn} visible={visible} />
    case 'choose_team':
      return (
        <Step icon={Users} title="Which team?">
          <p>This machine is on more than one team. The chat shows one at a time.</p>
          <div className="tc-step__choices">
            {status.teams.map((t) => (
              <Button
                disabled={busy !== null}
                key={t.id}
                onClick={() => void run(t.id, () => model.call('team::use', { team: t.id }))}
                variant="secondary"
              >
                {t.host ? `${t.host}'s team` : t.id} as {t.name}
              </Button>
            ))}
          </div>
          {problem}
        </Step>
      )
    case 'new_person':
      return (
        <Step icon={MessagesSquare} title={`Welcome, ${status.me?.display_name ?? status.team?.name ?? ''}`}>
          <p>
            You are joining {team}. Channels are open to the team; direct messages and private channels are encrypted on
            your machines, so only the people in them can read them.
          </p>
          <Button
            disabled={busy !== null || !status.online}
            onClick={() =>
              void run('create', async () => {
                const made = await model.call<{ recovery_code: string }>('setup::create')
                model.showRecovery(made.recovery_code)
              })
            }
            variant="primary"
          >
            {busy ? 'Making your keys…' : 'Start chatting'}
          </Button>
          {status.online ? null : <Offline />}
          {problem}
        </Step>
      )
    case 'new_machine':
      return <NewMachine model={model} onBack={onBack} status={status} />
    case 'refused':
      return (
        <Step icon={ShieldOff} title="This machine was turned away">
          <p>
            On another machine of <strong>@{status.me?.name ?? status.team?.name}</strong> somebody pressed “Not mine”.
            This one cannot open that person's chat, nor start over in their name.
          </p>
          <p>
            If that was a mistake, leave here and join again. If you came with an account, sign out of it on this
            machine and sign in again first. If you came with an invite, make a new one on the other machine, under Your
            machines.
          </p>
          <ActButton onAct={() => run('leave', () => model.call('team::leave'))} variant="primary">
            Leave the team on this machine
          </ActButton>
          {problem}
        </Step>
      )
    case 'removed':
      return (
        <Step icon={Laptop} title="This machine was removed from your chat">
          <p>
            One of your other machines, or an admin, signed it out, and what it had kept was deleted. If that was a
            mistake, it can ask to come in again.
          </p>
          <div className="tc-panel__actions">
            <Button
              disabled={busy !== null}
              onClick={() => void run('back', () => model.call('setup::come-back'))}
              variant="primary"
            >
              Ask to come in again
            </Button>
            <Button
              disabled={busy !== null}
              onClick={() => void run('leave', () => model.call('team::leave'))}
              variant="secondary"
            >
              Leave the team on this machine
            </Button>
          </div>
          {problem}
        </Step>
      )
    case 'started_over':
      return (
        <Step icon={Laptop} title="You started over on another machine">
          <p>
            The chat was set up again under your name, with new keys. If that was you, this machine can join it. If it
            was not, tell your team's admin now: somebody else may be using your name.
          </p>
          <Button
            disabled={busy !== null}
            onClick={() => void run('back', () => model.call('setup::come-back'))}
            variant="primary"
          >
            It was me, continue
          </Button>
          {problem}
        </Step>
      )
    case 'blocked':
      return <Blocked model={model} status={status} />
    default:
      return (
        <Step
          icon={MessagesSquare}
          title={status.stage === 'connecting' ? `Connecting to ${team}…` : 'Opening the chat…'}
        >
          <Skeleton className="tc-step__skeleton" />
          {status.error ? <p>{status.error.message}</p> : null}
        </Step>
      )
  }
}

const Offline = () => (
  <p className="tc-panel__faint">The team's server cannot be reached now. This goes on by itself when it can.</p>
)

/** What can be told of an invite before anybody is asked. */
function whatIsWrong(line: string): string | null {
  if (/^https?:\/\/\S+(\?context=\S+|#id[il]_\w+)$/.test(line)) return null
  if (!/^wss?:\/\//.test(line))
    return 'This is not an invite. Paste the whole line you got: it begins with wss:// or ws://.'
  if (/\s/.test(line)) return 'There is a space or a line break in it. Copy the invite again, the whole line.'
  return null
}

/** Who comes with an account pastes only the address. For everybody else that is an invite without its half. */
const whyRefused = (line: string, error: unknown): unknown =>
  line.includes('#') || !say(error).includes('no account to come with')
    ? error
    : new Error('This is only the address of the team. Paste the whole line you got, with the part after the #.')

function InviteForm({ hint, model }: { hint: string; model: ChatModel }) {
  const [invite, setInvite] = useState('')
  const [name, setName] = useState('')
  const named = forAnybody(invite)
  const { busy, run, problem } = useRun()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const line = invite.trim()
    void run('join', async () => {
      const cut = whatIsWrong(line)
      if (cut) throw new Error(cut)
      await model
        .call('team::join', named ? { invite: line, name: name.trim() } : { invite: line })
        .catch((error: unknown) => {
          throw whyRefused(line, error)
        })
    })
  }
  return (
    <form className="tc-form" onSubmit={submit}>
      <Field hint={hint} label="Your invite, or the team link">
        {(id) => (
          <Input
            autoCapitalize="none"
            autoComplete="off"
            autoFocus
            id={id}
            onChange={setInvite}
            placeholder="wss://team.example.com#idi_…"
            spellCheck={false}
            value={invite}
          />
        )}
      </Field>
      {named ? (
        <Field hint="One word. It signs what you write and cannot change later." label="Your name on the team">
          {(id) => <Input autoComplete="off" id={id} onChange={setName} spellCheck={false} value={name} />}
        </Field>
      ) : null}
      {problem}
      <Button disabled={busy !== null || !invite.trim() || (named && !name.trim())} type="submit" variant="primary">
        {busy ? 'Joining…' : 'Join'}
      </Button>
    </form>
  )
}

/** Somebody opened the team's link here. It joins nothing by itself, and says whose server it leads to. */
export function JoinByLink({
  model,
  status,
  address,
  onSignIn,
  onDecline,
}: {
  model: ChatModel
  status: Status
  address: string
  onSignIn: () => void
  onDecline: () => void
}) {
  const [signedOut, setSignedOut] = useState(false)
  const { busy, run, problem } = useRun()
  const host = hostOf(address)
  const known = status.teams.some((t) => t.id === host)
  const current = status.team && (status.team.host ? `${status.team.host}'s team` : status.team.id)
  const join = () =>
    run('join', async () => {
      setSignedOut(false)
      if (known) return model.call('team::use', { team: host })
      return model.call('team::join', { invite: address }).catch((error: unknown) => {
        setSignedOut(needsSignIn(error))
        throw error
      })
    })
  return (
    <Step icon={Users} title={known ? "Open this team's chat?" : "Join this team's chat?"}>
      <p>
        The link you opened is for the team on <strong className="tc-step__host">{host}</strong>.{' '}
        {known ? 'This machine is on it already.' : 'You come in with your own account, without an invite.'}
      </p>
      {known ? null : (
        <p className="tc-panel__faint">Join only a team you know: its people will see your name and picture.</p>
      )}
      {current ? (
        <p className="tc-panel__faint">
          The chat shows one team at a time. This machine stays on {current}, whose chat is closed here meanwhile.
        </p>
      ) : null}
      {problem}
      <div className="tc-panel__actions">
        {signedOut ? (
          <Button onClick={onSignIn} variant="primary">
            Sign in to iii cloud
          </Button>
        ) : null}
        <Button disabled={busy !== null} onClick={() => void join()} variant={signedOut ? 'secondary' : 'primary'}>
          {known ? 'Open' : busy ? 'Joining…' : 'Join'}
        </Button>
        <Button disabled={busy !== null} onClick={onDecline} variant="secondary">
          {current ? 'Not now' : 'I have an invite'}
        </Button>
      </div>
    </Step>
  )
}

/** The teams this person's account leads to. Those they are on from another machine open by themselves. */
function useFound(model: ChatModel, visible: boolean) {
  const [found, setFound] = useState<Found | null>(null)
  const [looking, setLooking] = useState(true)
  const [failed, setFailed] = useState(false)
  const busy = useRef(false)
  const look = useCallback(async () => {
    if (busy.current) return
    busy.current = true
    setLooking(true)
    try {
      setFound(await model.call<Found>('team::find'))
      setFailed(false)
    } catch {
      // What was found stays, and an invite leads there, too. Whether they are signed in is not known now.
      setFound((before) => ({ teams: before?.teams ?? [], opened: 0, sign_in: false }))
      setFailed(true)
    } finally {
      busy.current = false
      setLooking(false)
    }
  }, [model])
  // Signing in, or being given access, happens elsewhere, and whoever did it comes back here.
  useEffect(() => {
    if (!visible) return
    void look()
    window.addEventListener('focus', look)
    return () => window.removeEventListener('focus', look)
  }, [visible, look])
  return { found, looking, failed, look }
}

function Join({ model, visible, onSignIn }: { model: ChatModel; visible: boolean; onSignIn: () => void }) {
  const { found, looking, failed, look } = useFound(model, visible)
  const [invited, setInvited] = useState(false)
  const { busy, run, problem } = useRun()
  const teams = found?.teams ?? []
  const opening = !!found?.opened
  const nothing = !!found && !found.sign_in && !opening && teams.length === 0
  const join = (team: FoundTeam) => void run(team.id, () => model.call('team::join', { invite: team.address }))
  return (
    <Step icon={MessagesSquare} title="Join your team's chat">
      <p>Channels, direct messages and files, only for your team, on a server that is yours.</p>
      {opening || (looking && teams.length === 0) ? (
        <div className="tc-looking" role="status">
          <Skeleton className="tc-step__skeleton" />
          <p className="tc-panel__faint">
            {opening ? 'You are on it already. Opening your chat…' : 'Looking for your team…'}
          </p>
        </div>
      ) : null}
      {teams.length > 0 ? (
        <>
          <div className="tc-step__choices">
            {teams.map((team) => (
              <Card className="tc-found" key={team.id}>
                <ListItem
                  as="div"
                  className="tc-person"
                  description={team.name ? `You are @${team.name} there` : team.id}
                  label={team.computer}
                  leading={
                    <Tile>
                      <Users size={16} />
                    </Tile>
                  }
                />
                <Button disabled={busy !== null} onClick={() => join(team)} size="sm" variant="primary">
                  {busy === team.id ? 'Joining…' : team.name ? 'Open' : 'Join'}
                </Button>
              </Card>
            ))}
          </div>
          {teams.some((team) => !team.name) ? (
            <p className="tc-panel__faint">
              Your account opens {teams.length === 1 ? 'this computer' : 'these computers'}. On the team, its people see
              your name and picture.
            </p>
          ) : null}
        </>
      ) : null}
      {found?.sign_in && !looking ? (
        <>
          <p>Sign in to iii cloud, and your team shows up here. If you are on it already, your chat opens by itself.</p>
          <div className="tc-panel__actions">
            <Button onClick={onSignIn} variant="primary">
              Sign in to iii cloud
            </Button>
          </div>
        </>
      ) : null}
      {(nothing || failed) && !looking ? (
        <p className="tc-panel__faint">
          {failed
            ? 'Your team could not be looked up now. Try again in a moment, or use an invite.'
            : "No team found by your account. Whoever runs your team's computer can give your iii cloud account access to it, or send you an invite."}{' '}
          <button className="tc-link" onClick={() => void look()} type="button">
            Look again
          </button>
        </p>
      ) : null}
      {problem}
      {nothing || invited ? (
        <InviteForm
          hint="Whoever set the team up, or an admin, sends you one. Paste the whole line you got."
          model={model}
        />
      ) : opening ? null : (
        <button className="tc-link" onClick={() => setInvited(true)} type="button">
          I have an invite
        </button>
      )}
      <p className="tc-panel__faint">
        Is this the machine the team's chat should live on? Install the <code>chat-server</code> worker here, and this
        page sets the team up.
      </p>
    </Step>
  )
}

function NewMachine({ model, status, onBack }: { model: ChatModel; status: Status; onBack?: () => void }) {
  const [way, setWay] = useState<'machine' | 'code' | 'over'>('machine')
  const [code, setCode] = useState('')
  const [sure, setSure] = useState(false)
  const { busy, run, problem } = useRun()
  if (way === 'code') {
    return (
      <Step icon={KeyRound} title="Use your recovery code">
        <form
          className="tc-form"
          onSubmit={(e) => {
            e.preventDefault()
            void run('recover', () => model.call('setup::recover', { recovery_code: code }))
          }}
        >
          <Field hint="Capital letters and spaces do not matter." label="Recovery code">
            {(id) => (
              <Input
                autoCapitalize="none"
                autoComplete="off"
                autoFocus
                id={id}
                onChange={setCode}
                spellCheck={false}
                value={code}
              />
            )}
          </Field>
          {problem}
          <div className="tc-panel__actions">
            <Button disabled={busy !== null || !code.trim()} type="submit" variant="primary">
              {busy ? 'Opening…' : 'Open my chat'}
            </Button>
            <Button onClick={() => setWay('machine')} type="button" variant="secondary">
              Back
            </Button>
          </div>
        </form>
        <button className="tc-link" onClick={() => setWay('over')} type="button">
          I have neither another machine nor the code
        </button>
      </Step>
    )
  }
  if (way === 'over') {
    return (
      <Step icon={RotateCcw} title="Start over without your private messages">
        <p>
          Without another machine or the code, nobody can open your old private messages, on any machine. Starting over
          gives you new keys: you keep your name, the channels and what was said in open ones. Your team is told that
          your key changed, and has to accept it before writing to you in private.
        </p>
        <Checkbox
          checked={sure}
          label="I understand that my old private messages are lost"
          onChange={(e) => setSure(e.target.checked)}
        />
        {problem}
        <div className="tc-panel__actions">
          <Button
            disabled={!sure || busy !== null}
            onClick={() =>
              void run('over', async () => {
                const made = await model.call<{ recovery_code: string }>('setup::create', { start_over: true })
                model.showRecovery(made.recovery_code)
              })
            }
            variant="destructive"
          >
            {busy ? 'Starting over…' : 'Start over'}
          </Button>
          <Button onClick={() => setWay('machine')} variant="secondary">
            Back
          </Button>
        </div>
      </Step>
    )
  }
  return (
    <Step icon={Laptop} title="Let this machine in">
      <p>You already use the chat on another machine. For your private messages to open here, too:</p>
      <ol className="tc-step__list">
        <li>Open Team chat on that machine. It says that “{status.machine}” asks to come in.</li>
        <li>See that it shows this same code, and let this machine in.</li>
      </ol>
      {status.pairing_code ? <p className="tc-code">{status.pairing_code}</p> : <Offline />}
      <p className="tc-panel__faint">
        This page goes on by itself. You are coming in as <strong>@{status.me?.name ?? status.team?.name}</strong>.
      </p>
      {problem}
      <div className="tc-panel__actions">
        {onBack ? (
          <Button onClick={onBack} size="sm" variant="primary">
            Back to the channels
          </Button>
        ) : null}
        <Button onClick={() => setWay('code')} size="sm" variant="secondary">
          Use my recovery code instead
        </Button>
        <Button
          disabled={busy !== null}
          onClick={() => void run('ask', () => model.call('setup::ask-again'))}
          size="sm"
          variant="secondary"
        >
          {busy === 'ask' ? 'Asking…' : 'Ask again'}
        </Button>
        <Button
          disabled={busy !== null}
          onClick={() => void run('leave', () => model.call('team::leave'))}
          size="sm"
          variant="secondary"
        >
          This is not me, leave
        </Button>
      </div>
    </Step>
  )
}

function Blocked({ model, status }: { model: ChatModel; status: Status }) {
  const { busy, run, problem } = useRun()
  const error = status.error
  if (error?.code === 'NO_TEAM_HERE') return <Host model={model} />
  if (error?.code === 'HOST_IS_OFF') {
    return (
      <Step icon={ServerIcon} title="The team's chat lives on this machine">
        <p>People join from their own machines. Nobody chats from this one, and it cannot read private messages.</p>
        <Server model={model} />
        <p className="tc-panel__faint">
          To chat from this machine, too, turn on “Chat from this computer” in Settings, under Chat server.
        </p>
      </Step>
    )
  }
  if (error?.code === 'NOT_A_MEMBER') {
    return (
      <Step icon={Users} title="You are not on this team any more">
        <p>
          Somebody removed you, or this machine, from it. If that was a mistake, ask an admin for a new invite under the
          same name: your channels, messages and keys are still here.
        </p>
        <InviteForm hint="An admin makes one in Team chat, under Team." model={model} />
        <div className="tc-panel__group">
          <p className="tc-panel__faint">Or delete what this machine kept of the chat.</p>
          <div className="tc-panel__actions">
            <Button
              disabled={busy !== null}
              onClick={() => void run('leave', () => model.call('team::leave'))}
              size="sm"
              variant="secondary"
            >
              Leave the team on this machine
            </Button>
          </div>
        </div>
        {problem}
      </Step>
    )
  }
  const headline: Record<string, string> = {
    NO_IDENTITY_WORKER: 'The identity worker does not answer',
    VAULT_UNAVAILABLE: 'Your keys cannot be read',
    VAULT_BROKEN: 'Your keys cannot be read',
  }
  return (
    <Step icon={CircleAlert} title={headline[error?.code ?? ''] ?? 'The chat cannot be opened'}>
      <StatusPanel
        headline={error?.message ?? 'Something is missing.'}
        icon={<TriangleAlert size={16} />}
        variant="warn"
      />
      <p className="tc-panel__faint">It is tried again every few seconds.</p>
      <div className="tc-panel__actions">
        <Button disabled={busy !== null} onClick={() => void run('again', model.refresh)} size="sm" variant="secondary">
          Try now
        </Button>
      </div>
      {problem}
    </Step>
  )
}

/** The team's chat is on this machine and nobody has said who it belongs to. */
function Host({ model }: { model: ChatModel }) {
  const [name, setName] = useState('')
  const [url, setUrl] = useState('')
  const { busy, run, problem } = useRun()
  return (
    <Step icon={ServerIcon} title="Set up your team here">
      <p>
        The team's chat is going to live on this machine. Two things first; then you invite people, yourself included.
      </p>
      <form
        className="tc-form"
        onSubmit={(e) => {
          e.preventDefault()
          void run('setup', async () => {
            if (!isAddress(url)) throw new Error(ADDRESS)
            await model.identity('team::setup', { name: name.trim(), url: url.trim() })
            await model.refresh()
          })
        }}
      >
        <Field
          hint="Not your own name: you join from your own machine, like everybody else. Use your name only if you sit at this machine and will chat from it."
          label="Name of this machine on the team"
        >
          {(id) => (
            <Input
              autoCapitalize="none"
              autoComplete="off"
              autoFocus
              id={id}
              onChange={(next) => setName(next.toLowerCase().replace(/\s+/g, '-').replace(/^@/, ''))}
              placeholder="team-server"
              value={name}
            />
          )}
        </Field>
        <Field
          hint={
            <>
              The address of the <code>rbac-proxy</code> in front of this engine, not of the engine itself. Outside of
              your own network it has to begin with wss://.
            </>
          }
          label="Address for the others"
        >
          {(id) => (
            <Input
              autoCapitalize="none"
              autoComplete="off"
              id={id}
              onChange={setUrl}
              placeholder="wss://team.example.com"
              spellCheck={false}
              value={url}
            />
          )}
        </Field>
        {problem}
        <Button disabled={busy !== null || !name.trim() || !url.trim()} type="submit" variant="primary">
          {busy ? 'Setting up…' : 'Set up the team'}
        </Button>
      </form>
    </Step>
  )
}
