/** Who comes onto the team: the same on the server's own page and for an admin on their machine. */

import { Button, IconButton, Input, Switch, useConfirm } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Crown, X } from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useCallback, useEffect, useState } from 'react'
import type { Invite } from './api'
import { CopyButton, useWhen } from './bits'
import { Field } from './dialogs'
import type { ChatModel } from './model'

export function Group({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="tc-group">
      <header>
        <h3>{title}</h3>
        {action}
      </header>
      {children}
    </section>
  )
}

export function InviteText({ invite, text }: { invite: Invite; text: string }) {
  return (
    <div className="tc-secret">
      <div>
        <code>{invite.invite}</code>
        <CopyButton label="Copy invite" text={invite.invite} />
      </div>
      <p>{text}</p>
    </div>
  )
}

interface OpenInvite {
  id: string
  name: string
  admin: boolean
  expires_at: string
}

interface Member {
  name: string
  display_name: string
  admin: boolean
  machines: unknown[]
}

interface TeamList {
  host: string | null
  members: Member[]
  invites: OpenInvite[]
}

const at = (server: string | null) => (server ? { server } : {})

export function Invites({
  model,
  server,
  changed,
  first,
}: {
  model: ChatModel
  /** The team of another engine; null for the one of this engine. */
  server: string | null
  /** Another value reads the open invites again. */
  changed: unknown
  /** Nobody is on the team yet. */
  first?: boolean
}) {
  const when = useWhen()
  const [open, setOpen] = useState<OpenInvite[]>([])
  const [made, setMade] = useState<Invite | null>(null)
  const [name, setName] = useState('')
  const [admin, setAdmin] = useState(first ?? false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const read = useCallback(async () => {
    try {
      const { invites } = await model.identity<TeamList>('team::get', at(server))
      setOpen(invites)
      // An invite that was used is no longer one to send.
      setMade((m) => (m && invites.some((i) => i.id === m.id) ? m : null))
    } catch {
      // The list of open invites is a convenience: without it everything else still works.
      setOpen([])
    }
  }, [model, server])
  // biome-ignore lint/correctness/useExhaustiveDependencies: `changed` asks for it
  useEffect(() => void read(), [read, changed])

  const run = async (what: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    try {
      await what()
      await read()
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setBusy(false)
    }
  }
  const invite = (e: FormEvent) => {
    e.preventDefault()
    void run(async () => {
      setMade(await model.identity<Invite>('member::invite', { name: name.trim(), admin, ...at(server) }))
      setName('')
      setAdmin(false)
    })
  }

  return (
    <>
      <Group title={first ? 'Invite yourself first' : 'Invite somebody'}>
        <form className="tc-form" onSubmit={invite}>
          <Field
            hint={
              first
                ? 'Your name on the team, without spaces. You join from your own machine, with the invite you get here.'
                : 'Without spaces. It is how others mention them, and it stays.'
            }
            label={first ? 'Your name' : 'What the team calls them'}
          >
            {(id) => (
              <Input
                autoCapitalize="none"
                autoComplete="off"
                id={id}
                onChange={(next) => setName(next.toLowerCase().replace(/\s+/g, '-').replace(/^@/, ''))}
                placeholder={first ? 'ana' : 'bia'}
                value={name}
              />
            )}
          </Field>
          <label className="tc-switch">
            <span>
              <strong>Admin</strong>
              <small>Can invite and remove people from their own machine.</small>
            </span>
            <Switch aria-label="Admin" checked={admin} onChange={(e) => setAdmin(e.target.checked)} />
          </label>
          {error ? (
            <p className="tc-form__error" role="alert">
              {error}
            </p>
          ) : null}
          <Button disabled={busy || !name.trim()} type="submit" variant="primary">
            {busy ? 'One moment…' : 'Make an invite'}
          </Button>
        </form>
        {made ? (
          <InviteText
            invite={made}
            text={`Send it to ${made.name} as you would a password. They open Team chat on their machine and paste it. It works once, until ${when.short(Date.parse(made.expires_at))}.`}
          />
        ) : null}
      </Group>
      {open.length > 0 ? (
        <Group title="Invited, not here yet">
          <ul className="tc-people">
            {open.map((i) => (
              <li key={i.id}>
                <span className="tc-person">
                  <span className="tc-person__name">{i.name}</span>
                  <span className="tc-row__note">until {when.short(Date.parse(i.expires_at))}</span>
                </span>
                <IconButton
                  label={`Take ${i.name}'s invite back`}
                  onClick={() => void run(() => model.identity('member::remove', { who: i.id, ...at(server) }))}
                  size="sm"
                >
                  <X size={16} />
                </IconButton>
              </li>
            ))}
          </ul>
        </Group>
      ) : null}
    </>
  )
}

/** The page of the computer the chat lives on, when nobody chats from it: who is on the team, and who comes. */
export function Server({ model }: { model: ChatModel }) {
  const [team, setTeam] = useState<TeamList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { confirm, dialog } = useConfirm()
  const read = useCallback(async () => {
    try {
      setTeam(await model.identity<TeamList>('team::get'))
      setError(null)
    } catch (e) {
      setError(errorMessage(e))
    }
  }, [model])
  useEffect(() => {
    void read()
    const target = 'iii::chat-client-ui::team'
    const off = model.iii.on(target, () => void read())
    const unobserve = model.iii.observe('identity::on-change', `${target}::${model.iii.browserId}`)
    return () => {
      off()
      unobserve()
    }
  }, [model, read])
  if (error) return <p className="tc-form__error">{error}</p>
  if (!team) return null
  return (
    <div className="tc-server">
      {dialog}
      <Invites changed={team} first={team.members.length === 0 && team.invites.length === 0} model={model} server={null} />
      {team.members.length > 0 ? (
        <Group title={`${team.members.length} ${team.members.length === 1 ? 'person' : 'people'}`}>
          <ul className="tc-people">
            {team.members.map((m) => (
              <li key={m.name}>
                <span className="tc-person">
                  <span className="tc-person__name">{m.display_name || m.name}</span>
                  {m.admin ? <Crown aria-label="Admin" className="tc-row__mark" size={16} /> : null}
                  <span className="tc-row__note">
                    {m.machines.length} {m.machines.length === 1 ? 'machine' : 'machines'}
                  </span>
                </span>
                <IconButton
                  label={`Remove ${m.name}`}
                  onClick={async () => {
                    const yes = await confirm({
                      title: `Remove ${m.display_name || m.name} from the team?`,
                      description:
                        'All their machines are signed out at once, from everything the team shares and not only the chat. What they wrote stays.',
                      confirmLabel: 'Remove from team',
                      tone: 'danger',
                    })
                    if (!yes) return
                    try {
                      await model.identity('member::remove', { who: m.name })
                      await read()
                    } catch (e) {
                      setError(errorMessage(e))
                    }
                  }}
                  size="sm"
                >
                  <X size={16} />
                </IconButton>
              </li>
            ))}
          </ul>
        </Group>
      ) : null}
    </div>
  )
}
