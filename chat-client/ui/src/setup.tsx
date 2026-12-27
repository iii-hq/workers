/** Everything before the chat can be used on this machine, one question at a time. */

import { Button, Checkbox, Input, Skeleton, StatusPanel } from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { Check, Copy, Download } from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useState } from 'react'
import type { Status } from './api'
import { ActButton } from './bits'
import { Field } from './dialogs'
import { Server } from './invites'
import type { ChatModel } from './model'
import { say } from './say'
import { save } from './transfer'

function Step({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="tc-step">
      <div className="tc-step__inner">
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
    <div className="tc-recovery">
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
    </div>
  )
}

export function Setup({ model, status, recovery }: { model: ChatModel; status: Status; recovery: string | null }) {
  const { busy, run, problem } = useRun()
  if (recovery) {
    return (
      <Step title="Save your recovery code">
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
      return <Join model={model} />
    case 'choose_team':
      return (
        <Step title="Which team?">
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
        <Step title={`Welcome, ${status.me?.display_name ?? status.team?.name ?? ''}`}>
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
      return <NewMachine model={model} status={status} />
    case 'refused':
      return (
        <Step title="This machine was turned away">
          <p>
            On another machine of <strong>@{status.me?.name ?? status.team?.name}</strong> somebody pressed “Not mine”.
            This one cannot open that person's chat, nor start over in their name.
          </p>
          <p>
            If that was a mistake, leave here, make a new invite on the other machine under Your machines, and paste it
            here.
          </p>
          <ActButton onAct={() => run('leave', () => model.call('team::leave'))} variant="primary">
            Leave the team on this machine
          </ActButton>
          {problem}
        </Step>
      )
    case 'removed':
      return (
        <Step title="This machine was removed from your chat">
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
        <Step title="You started over on another machine">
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
        <Step title={status.stage === 'connecting' ? `Connecting to ${team}…` : 'Opening the chat…'}>
          <Skeleton className="tc-step__skeleton" />
          {status.error ? <p>{status.error.message}</p> : null}
        </Step>
      )
  }
}

const Offline = () => (
  <p className="tc-panel__faint">The team's server cannot be reached now. This goes on by itself when it can.</p>
)

/** What an invite's code has after the `#`, as the identity worker makes them today. */
const INVITE_CODE = 68

/** What can be told of an invite before anybody is asked. */
function whatIsWrong(line: string): string | null {
  if (!/^wss?:\/\//.test(line))
    return 'This is not an invite. Paste the whole line you got: it begins with wss:// or ws://.'
  if (/\s/.test(line)) return 'There is a space or a line break in it. Copy the invite again, the whole line.'
  return null
}

/** Why the team did not take it, when the line itself says so better than the server can. */
function whyRefused(line: string, error: unknown): unknown {
  const code = line.split('#')[1]
  if (code === undefined) {
    return new Error('This is only the address of the team. Paste the whole line you got, with the part after the #.')
  }
  if (code.length < INVITE_CODE) return new Error('This invite was cut short. Copy it again, the whole line.')
  return error
}

function InviteForm({ hint, model }: { hint: string; model: ChatModel }) {
  const [invite, setInvite] = useState('')
  const { busy, run, problem } = useRun()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const line = invite.trim()
    void run('join', async () => {
      const cut = whatIsWrong(line)
      if (cut) throw new Error(cut)
      await model.call('team::join', { invite: line }).catch((error: unknown) => {
        throw whyRefused(line, error)
      })
    })
  }
  return (
    <form className="tc-form" onSubmit={submit}>
      <Field hint={hint} label="Your invite">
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
      {problem}
      <Button disabled={busy !== null || !invite.trim()} type="submit" variant="primary">
        {busy ? 'Joining…' : 'Join'}
      </Button>
    </form>
  )
}

function Join({ model }: { model: ChatModel }) {
  return (
    <Step title="Join your team's chat">
      <p>Channels, direct messages and files, only for your team, on a server that is yours.</p>
      <InviteForm
        hint="Whoever set the team up, or an admin, makes one for you. Paste the whole line you got."
        model={model}
      />
      <p className="tc-panel__faint">
        Is this the machine the team's chat should live on? Install the <code>chat-server</code> worker here, and this
        page sets the team up.
      </p>
    </Step>
  )
}

function NewMachine({ model, status }: { model: ChatModel; status: Status }) {
  const [way, setWay] = useState<'machine' | 'code' | 'over'>('machine')
  const [code, setCode] = useState('')
  const [sure, setSure] = useState(false)
  const { busy, run, problem } = useRun()
  if (way === 'code') {
    return (
      <Step title="Use your recovery code">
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
      <Step title="Start over without your private messages">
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
    <Step title="Let this machine in">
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
      <Step title="The team's chat lives on this machine">
        <p>
          People join from their own machines, with an invite you make here. Nobody chats from this one, and it cannot
          read private messages.
        </p>
        <Server model={model} />
        <p className="tc-panel__faint">
          To chat from this machine, too, turn on <code>host_can_chat</code> in the chat-server settings.
        </p>
      </Step>
    )
  }
  if (error?.code === 'NOT_A_MEMBER') {
    return (
      <Step title="You are not on this team any more">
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
    <Step title={headline[error?.code ?? ''] ?? 'The chat cannot be opened'}>
      <StatusPanel headline={error?.message ?? 'Something is missing.'} variant="warn" />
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
  const open = /^wss?:\/\/\S+$/.test(url.trim())
  return (
    <Step title="Set up your team here">
      <p>
        The team's chat is going to live on this machine. Two things first; then you invite people, yourself included.
      </p>
      <form
        className="tc-form"
        onSubmit={(e) => {
          e.preventDefault()
          void run('setup', async () => {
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
        <Button disabled={busy !== null || !name.trim() || !open} type="submit" variant="primary">
          {busy ? 'Setting up…' : 'Set up the team'}
        </Button>
      </form>
    </Step>
  )
}
