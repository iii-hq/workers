/** Who comes onto the team: the same on the server's own page and for an admin on their machine. */

import {
  Badge,
  Button,
  Card,
  IconButton,
  Input,
  ListItem,
  SettingsSection,
  StatusPanel,
  uiClasses,
  useConfirm,
} from '@iii-dev/console-ui'
import { TriangleAlert, X } from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useCallback, useEffect, useState } from 'react'
import type { Invite } from './api'
import { CopyButton, CopyTextButton, Face, SwitchRow, useWhen } from './bits'
import { enterSubmits } from './dialogs'
import { Field } from './form'
import type { ChatModel } from './model'
import { say } from './say'
import { at, isAddress, type TeamList, teamLink } from './team'

export function Group({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <SettingsSection action={action} className="tc-group" title={<span className={uiClasses.eyebrow}>{title}</span>}>
      {children}
    </SettingsSection>
  )
}

export function InviteText({ invite, text }: { invite: Invite; text: string }) {
  return (
    <Card className="tc-secret">
      <div>
        <code>{invite.invite}</code>
        <CopyButton label="Copy invite" text={invite.invite} />
      </div>
      <p>{text}</p>
    </Card>
  )
}

/** Nothing on a team that takes invites only. */
export function TeamLink({ team }: { team: TeamList | null }) {
  const link = teamLink(team)
  if (!link) return null
  return (
    <Group title="Team link">
      <p className="tc-panel__faint">
        Whoever has an account that this team lets in needs no invite: they open Team chat on their own machine, where
        the <code>chat-client</code> worker is, and press Join. This link opens it there. There is no secret in it.
      </p>
      <CopyTextButton label="Copy team link" text={link} />
    </Group>
  )
}

export const ADDRESS = 'An address begins with wss://, or with ws:// inside your own network.'

/** Every invite carries this address, so a wrong one is said here, and corrected here. */
function Address({ model, team, onChanged }: { model: ChatModel; team: TeamList; onChanged: () => Promise<void> }) {
  const url = team.url ?? ''
  const [answers, setAnswers] = useState(true)
  const [next, setNext] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    setAnswers(true)
    if (!url) return
    let stale = false
    model.call<{ answers: boolean }>('team::reach', { url }).then(
      (r) => !stale && setAnswers(r.answers),
      () => {},
    )
    return () => {
      stale = true
    }
  }, [model, url])
  const save = async (e: FormEvent) => {
    e.preventDefault()
    if (next === null) return
    setBusy(true)
    setError(null)
    try {
      if (!isAddress(next)) throw new Error(ADDRESS)
      await model.identity('team::setup', { name: team.host, url: next.trim() })
      await onChanged()
      setNext(null)
    } catch (e) {
      setError(say(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Group title="Address for the others">
      {next === null ? (
        <>
          <div className="tc-address">
            <code>{url}</code>
            <Button onClick={() => setNext(url)} size="sm" variant="secondary">
              Change
            </Button>
          </div>
          {answers ? null : (
            <StatusPanel
              detail="At least not to this computer. Every invite carries this address: with a wrong one nobody can join."
              headline="Nothing answers at this address"
              icon={<TriangleAlert size={16} />}
              variant="warn"
            />
          )}
        </>
      ) : (
        <form className="tc-form" onSubmit={save}>
          <Field
            hint="Whoever is on the team already goes on as before. Invites you made until now carry the old address: make new ones."
            label="New address"
          >
            {(id) => (
              <Input
                autoCapitalize="none"
                autoComplete="off"
                autoFocus
                id={id}
                onChange={setNext}
                placeholder="wss://team.example.com"
                spellCheck={false}
                value={next}
              />
            )}
          </Field>
          {error ? (
            <p className="tc-form__error" role="alert">
              {error}
            </p>
          ) : null}
          <div className="tc-panel__actions">
            <Button disabled={busy || !next.trim()} type="submit" variant="primary">
              {busy ? 'Saving…' : 'Save'}
            </Button>
            <Button
              onClick={() => {
                setNext(null)
                setError(null)
              }}
              type="button"
              variant="secondary"
            >
              Cancel
            </Button>
          </div>
        </form>
      )}
    </Group>
  )
}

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
  /** Nobody is on the team yet, and an invite is the way in. */
  first?: boolean
}) {
  const when = useWhen()
  const [team, setTeam] = useState<TeamList | null>(null)
  const open = team?.invites ?? []
  const members = team?.members ?? []
  const [made, setMade] = useState<Invite | null>(null)
  const [name, setName] = useState('')
  const [admin, setAdmin] = useState(first ?? false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const read = useCallback(async () => {
    try {
      const team = await model.identity<TeamList>('team::get', at(server))
      const { invites } = team
      setTeam(team)
      // An invite that was used is no longer one to send.
      setMade((m) => (m && invites.some((i) => i.id === m.id) ? m : null))
    } catch {
      // The list of open invites is a convenience: without it everything else still works.
      setTeam((t) => t && { ...t, invites: [] })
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
      setError(say(e))
    } finally {
      setBusy(false)
    }
  }
  // An invite with a name of the team is not for a new person: it lets one more machine in as that one.
  const known = members.find((m) => m.name.toLowerCase() === name.trim())
  const called = known?.display_name || known?.name
  const invited = !known && open.some((i) => i.name === name.trim())
  const invite = (e: FormEvent) => {
    e.preventDefault()
    void run(async () => {
      setMade(
        await model.identity<Invite>('member::invite', {
          name: name.trim(),
          ...(known ? {} : { admin }),
          ...at(server),
        }),
      )
      setName('')
      setAdmin(false)
    })
  }

  return (
    <>
      {server === null && team?.url ? <Address model={model} onChanged={read} team={team} /> : null}
      <TeamLink team={team} />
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
          {known ? (
            <StatusPanel
              detail={`${known.active ? `This invite adds a machine to ${called}: whoever has it asks to come in as them.` : `Whoever has this invite comes back as ${called}, with their name and conversations.`} For somebody else, choose another name.`}
              headline={known.active ? `${called} is on the team already` : `${called} was on the team before`}
              icon={<TriangleAlert size={16} />}
              variant="warn"
            />
          ) : (
            <SwitchRow
              checked={admin}
              description="Can invite and remove people from their own machine. Reads no private messages."
              label="Admin"
              onChange={setAdmin}
              onKeyDownCapture={enterSubmits}
            />
          )}
          {invited ? (
            <StatusPanel
              detail="Whoever comes with either invite is the same person on the team. For somebody else, choose another name."
              headline={`${name.trim()} is invited already`}
              icon={<TriangleAlert size={16} />}
              variant="warn"
            />
          ) : null}
          {error ? (
            <p className="tc-form__error" role="alert">
              {error}
            </p>
          ) : null}
          <Button disabled={busy || !name.trim()} type="submit" variant="primary">
            {busy
              ? 'One moment…'
              : known
                ? known.active
                  ? `Invite one more machine of ${called}`
                  : `Invite ${called} back`
                : 'Make an invite'}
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
        <Group title="Invites not used yet">
          <ul className="tc-people">
            {open.map((i) => (
              <li key={i.id}>
                <ListItem
                  as="div"
                  className="tc-person"
                  description={
                    <span title={when.full(Date.parse(i.expires_at))}>
                      {members.some((m) => m.active && m.name === i.name) ? 'One more machine, until ' : 'Until '}
                      {when.short(Date.parse(i.expires_at))}, {when.time(Date.parse(i.expires_at))}
                    </span>
                  }
                  label={i.anyone ? `Invite link, ${i.used ?? 0} joined` : i.name}
                  leading={<Face name={i.anyone ? 'link' : i.name} />}
                />
                <IconButton
                  label={i.anyone ? 'Turn off this invite link' : `Take ${i.name}'s invite back`}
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
      setError(say(e))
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
      <Invites
        changed={team}
        first={team.members.length === 0 && team.invites.length === 0 && !teamLink(team)}
        model={model}
        server={null}
      />
      {team.members.length > 0 ? (
        <Group title={`${team.members.length} ${team.members.length === 1 ? 'person' : 'people'}`}>
          <ul className="tc-people">
            {team.members.map((m) => (
              <li key={m.name}>
                <ListItem
                  as="div"
                  className="tc-person"
                  description={`${m.machines.length} ${m.machines.length === 1 ? 'machine' : 'machines'}`}
                  label={m.display_name || m.name}
                  leading={<Face name={m.display_name || m.name} />}
                  trailing={m.admin ? <Badge>Admin</Badge> : null}
                />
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
                      setError(say(e))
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
