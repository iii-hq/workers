import { Badge, Button, IconButton, Input, ListItem, StatusPanel, useConfirm } from '@iii-dev/console-ui'
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  BadgeCheck,
  Info,
  KeyRound,
  Laptop,
  LogOut,
  MessageCircle,
  PenLine,
  ShieldAlert,
  ShieldCheck,
  UserPlus,
  X,
} from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import { type Conversation, type Invite, type Person, THIS_ENGINE } from './api'
import { ActButton, Avatar, CopyTextButton, SwitchRow, Tile, useWhen } from './bits'
import { AddPeople, channelName, Field, isName } from './dialogs'
import { Group, Invites, InviteText, TeamLink } from './invites'
import { useChat } from './model'
import { useScreen } from './screen'
import { RecoveryCode } from './setup'
import { addressForAccount, at, linkTo, type TeamList, teamLink } from './team'

export function Panel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const { narrow } = useScreen()
  return (
    <section aria-label={title} className="tc-side">
      <header className="tc-bar">
        {narrow ? (
          <IconButton label="Back" onClick={onClose} size="md">
            <ArrowLeft size={16} />
          </IconButton>
        ) : null}
        <span className="tc-bar__title">
          <strong>{title}</strong>
        </span>
        {narrow ? null : (
          <IconButton label="Close" onClick={onClose} size="sm">
            <X size={16} />
          </IconButton>
        )}
      </header>
      <div className="tc-panel">{children}</div>
    </section>
  )
}

/* one conversation */

export function Details({ conversation: c, onClose }: { conversation: Conversation; onClose: () => void }) {
  const { model, people, me, act, openPerson, status, outside } = useScreen()
  const { confirm, dialog } = useConfirm()
  const [adding, setAdding] = useState(false)
  const [editing, setEditing] = useState(false)
  const channel = c.kind !== 'direct'
  const can = c.member && !c.archived && status.online && !outside
  const change = (payload: Record<string, unknown>) =>
    act(() => model.call('conversation::update', { conversation: c.id, ...payload }))
  return (
    <Panel onClose={onClose} title={channel ? `#${c.title}` : c.title}>
      {dialog}
      {channel ? (
        editing ? (
          <EditChannel conversation={c} onDone={() => setEditing(false)} onSave={change} />
        ) : (
          <Group
            action={
              can && !c.main ? (
                <Button onClick={() => setEditing(true)} size="sm" variant="secondary">
                  <PenLine size={16} /> Edit
                </Button>
              ) : null
            }
            title="About"
          >
            <p className="tc-panel__text">{c.topic || 'Nobody has said what this channel is for yet.'}</p>
            <p className="tc-panel__faint">
              {c.kind === 'private'
                ? 'Private: only the people below can see it, and it is encrypted on your machines.'
                : 'Open: everyone on the team can find, read and join it, and whoever runs the team’s server could read it, too.'}
            </p>
          </Group>
        )
      ) : (
        <Group title="About">
          <p className="tc-panel__faint">
            Encrypted on your machines. The server keeps what it cannot read, and knows who writes to whom and when.
          </p>
        </Group>
      )}
      {c.member && !outside ? (
        <SwitchRow
          checked={c.muted}
          description="No notices and no count, unless somebody names you."
          label="Mute"
          onChange={(muted) => void act(() => model.call('conversation::mute', { conversation: c.id, muted }))}
        />
      ) : null}
      <Group
        action={
          channel && can ? (
            <Button onClick={() => setAdding(true)} size="sm" variant="secondary">
              <UserPlus size={16} /> Add
            </Button>
          ) : null
        }
        title={`${c.people.length} ${c.people.length === 1 ? 'person' : 'people'}`}
      >
        <ul className="tc-people">
          {c.people.map((ref) => {
            const p = people.find((x) => x.name === ref.name)
            return (
              <li key={ref.name}>
                <PersonRow onOpen={() => openPerson(ref.name)} person={p ?? { ...GONE, ...ref }} />
                {channel && can && !c.main && ref.name !== me?.name ? (
                  <IconButton
                    label={`Remove ${ref.display_name} from this channel`}
                    onClick={async () => {
                      const yes = await confirm({
                        title: `Remove ${ref.display_name} from #${c.title}?`,
                        description:
                          c.kind === 'private'
                            ? 'They keep what they already read, and cannot read what is said from now on.'
                            : 'They can still read it, and join again.',
                        confirmLabel: 'Remove',
                        tone: 'danger',
                      })
                      if (yes)
                        await act(() => model.call('conversation::remove', { conversation: c.id, person: ref.name }))
                    }}
                    size="sm"
                  >
                    <X size={16} />
                  </IconButton>
                ) : null}
              </li>
            )
          })}
        </ul>
      </Group>
      {channel && !c.main && !outside ? (
        <div className="tc-panel__actions">
          {c.member && !c.archived ? (
            <ActButton
              disabled={!status.online}
              onAct={async () => {
                const last = c.kind === 'private' && c.people.length === 1
                const yes = await confirm({
                  title: last ? `Leave #${c.title} for good?` : `Leave #${c.title}?`,
                  description: last
                    ? 'You are the last one here. Once you leave, nobody can open this channel again, not even you, and what was said in it is lost.'
                    : c.kind === 'private'
                      ? 'You will not see it any more, until somebody in it adds you again.'
                      : 'You can join again at any time.',
                  confirmLabel: last ? 'Leave and lose it' : 'Leave',
                  ...(last ? { tone: 'danger' as const } : {}),
                })
                if (yes && (await act(() => model.call('conversation::leave', { conversation: c.id })))) onClose()
              }}
              size="sm"
              variant="secondary"
            >
              <LogOut size={16} /> Leave channel
            </ActButton>
          ) : null}
          {c.member ? (
            <ActButton
              disabled={!status.online}
              onAct={async () => {
                const yes =
                  c.archived ||
                  (await confirm({
                    title: `Archive #${c.title}?`,
                    description:
                      'Nobody can write in it until it is restored. What was said can still be read and found.',
                    confirmLabel: 'Archive',
                  }))
                if (yes) await change({ archived: !c.archived })
              }}
              size="sm"
              variant="secondary"
            >
              {c.archived ? <ArchiveRestore size={16} /> : <Archive size={16} />}
              {c.archived ? 'Restore channel' : 'Archive channel'}
            </ActButton>
          ) : null}
        </div>
      ) : null}
      {adding ? <AddPeople conversation={c} onClose={() => setAdding(false)} /> : null}
    </Panel>
  )
}

/** Somebody the team's list does not name any more. */
const GONE: Person = {
  name: '',
  display_name: '',
  avatar_url: null,
  me: false,
  admin: false,
  active: false,
  in_chat: false,
  key_changed: false,
  verified: false,
}

function EditChannel({
  conversation: c,
  onSave,
  onDone,
}: {
  conversation: Conversation
  onSave: (payload: Record<string, unknown>) => Promise<boolean>
  onDone: () => void
}) {
  const [name, setName] = useState(c.title)
  const [topic, setTopic] = useState(c.topic)
  const [saving, setSaving] = useState(false)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (saving) return
    const payload = {
      ...(name !== c.title ? { name } : {}),
      ...(topic.trim() !== c.topic ? { topic: topic.trim() } : {}),
    }
    setSaving(true)
    const saved = Object.keys(payload).length === 0 || (await onSave(payload))
    setSaving(false)
    if (saved) onDone()
  }
  return (
    <form className="tc-form" onSubmit={submit}>
      <Field label="Name">
        {(id) => (
          <Input autoFocus id={id} maxLength={60} onChange={(next) => setName(channelName(next))} value={name} />
        )}
      </Field>
      <Field label="What it is for">
        {(id) => <Input id={id} maxLength={250} onChange={setTopic} value={topic} />}
      </Field>
      <div className="tc-form__foot">
        <Button onClick={onDone} size="sm" type="button" variant="secondary">
          Cancel
        </Button>
        <Button disabled={saving || !isName(name)} size="sm" type="submit" variant="primary">
          {saving ? 'Saving…' : 'Save'}
        </Button>
      </div>
    </form>
  )
}

/* people */

function PersonRow({ person: p, onOpen }: { person: Person; onOpen: () => void }) {
  return (
    <ListItem
      className="tc-person"
      description={!p.active ? 'Left the team' : !p.in_chat ? 'Not here yet' : `@${p.name}`}
      label={
        <>
          {p.display_name}
          {p.me ? ' (you)' : ''}
        </>
      }
      leading={<Avatar person={p} />}
      onClick={onOpen}
      trailing={
        <>
          {p.key_changed ? (
            <Badge variant="warn">
              <ShieldAlert size={16} /> Key changed
            </Badge>
          ) : p.verified ? (
            <BadgeCheck aria-label="Verified" size={16} />
          ) : null}
          {p.admin ? <Badge>Admin</Badge> : null}
        </>
      }
    />
  )
}

export function Team({ onClose }: { onClose: () => void }) {
  const { model, status, people, me, openPerson } = useScreen()
  const here = status.team?.id === THIS_ENGINE
  const active = people.filter((p) => p.active)
  const invites = here || me?.admin
  const server = here ? null : (status.team?.id ?? null)
  const [team, setTeam] = useState<TeamList | null>(null)
  useEffect(() => {
    if (invites) return
    let stale = false
    model.identity<TeamList>('team::get', at(server)).then(
      (t) => !stale && setTeam(t),
      // Only the link comes from it.
      () => {},
    )
    return () => {
      stale = true
    }
  }, [model, server, invites])
  return (
    <Panel onClose={onClose} title="Team">
      {invites ? <Invites changed={active.length} model={model} server={server} /> : <TeamLink team={team} />}
      <Group title={`${active.length} ${active.length === 1 ? 'person' : 'people'}`}>
        <ul className="tc-people">
          {active.map((p) => (
            <li key={p.name}>
              <PersonRow onOpen={() => openPerson(p.name)} person={p} />
            </li>
          ))}
        </ul>
        {invites || teamLink(team) ? null : (
          <p className="tc-panel__faint">An admin of the team can invite more people.</p>
        )}
      </Group>
    </Panel>
  )
}

export function PersonPanel({ name, onClose }: { name: string; onClose: () => void }) {
  const { model, status, people, me, act, openDirect, outside } = useScreen()
  const { confirm, dialog } = useConfirm()
  const p = people.find((x) => x.name === name)
  const [safety, setSafety] = useState<{ number: string } | null>(null)
  const inChat = p?.in_chat && !p.me && !outside
  const changed = p?.key_changed
  // biome-ignore lint/correctness/useExhaustiveDependencies: another key has another number
  useEffect(() => {
    setSafety(null)
    if (!inChat) return
    let stale = false
    model.call<{ number: string }>('person::safety', { person: name }).then(
      (s) => !stale && setSafety(s),
      () => {},
    )
    return () => {
      stale = true
    }
  }, [model, name, inChat, changed])
  if (!p) {
    return (
      <Panel onClose={onClose} title={name}>
        <p className="tc-panel__faint">They are not on the team any more.</p>
      </Panel>
    )
  }
  const here = status.team?.id === THIS_ENGINE
  return (
    <Panel onClose={onClose} title={p.display_name}>
      {dialog}
      <div className="tc-card">
        <Avatar person={p} size="lg" />
        <div>
          <strong>{p.display_name}</strong>
          <span>@{p.name}</span>
          <span>
            {!p.active
              ? 'Left the team'
              : p.admin
                ? 'Admin'
                : p.in_chat
                  ? 'On the team'
                  : 'Has not opened the chat yet'}
          </span>
        </div>
      </div>
      {p.active && (p.in_chat || p.me) && !outside ? (
        <div className="tc-panel__actions">
          <ActButton onAct={() => act(() => openDirect(p.name))} size="sm" variant="primary">
            <MessageCircle size={16} /> {p.me ? 'Notes to yourself' : 'Message'}
          </ActButton>
        </div>
      ) : null}
      {p.active && !p.in_chat && !p.me ? (
        <p className="tc-panel__faint">
          Private messages are locked for {p.display_name}'s machines, so they need to open Team chat once before you
          can write to them. In open channels you can already mention them.
        </p>
      ) : null}
      {p.key_changed && !outside ? (
        <StatusPanel
          action={
            <Button
              onClick={async () => {
                const yes = await confirm({
                  title: `Accept ${p.display_name}'s new key?`,
                  description: `Do it only after ${p.display_name} told you, in person or on a call, that they started over. Otherwise somebody else may be reading.`,
                  confirmLabel: 'Accept new key',
                })
                if (yes) await act(() => model.call('person::trust', { person: p.name }))
              }}
              size="sm"
              variant="secondary"
            >
              Accept new key
            </Button>
          }
          className="tc-told"
          detail={`This happens when ${p.display_name} lost every machine and started over. It would look the same if somebody took their place. Ask them, not in this chat.`}
          headline={`${p.display_name}'s security key changed`}
          icon={<ShieldAlert size={16} />}
          variant="warn"
        />
      ) : null}
      {safety ? (
        <Group title="Safety number">
          <p className="tc-panel__faint">
            Compare it with {p.display_name} in person or on a call: they find it here, under your name. When both of
            you see the same, nobody is in between. If it is not the same, write nothing private and tell your team's
            admin.
          </p>
          <p className="tc-safety">{safety.number}</p>
          <SwitchRow
            checked={p.verified}
            description="This machine remembers it; your others do not."
            label={
              p.verified ? (
                <span className="tc-switch__said">
                  <ShieldCheck size={16} /> You compared it
                </span>
              ) : (
                'We compared it, and it is the same'
              )
            }
            onChange={(verified) => void act(() => model.call('person::verify', { person: p.name, verified }))}
          />
        </Group>
      ) : null}
      {(here || me?.admin) && !p.me && p.active ? (
        <div className="tc-panel__actions">
          <Button
            onClick={async () => {
              const yes = await confirm({
                title: `Remove ${p.display_name} from the team?`,
                description: `All their machines are signed out at once, from everything the team shares and not only the chat. What they wrote stays.`,
                confirmLabel: 'Remove from team',
                tone: 'danger',
              })
              const server = here ? {} : { server: status.team?.id }
              if (yes && (await act(() => model.identity('member::remove', { who: p.name, ...server })))) onClose()
            }}
            size="sm"
            variant="destructive"
          >
            Remove from team
          </Button>
        </div>
      ) : null}
    </Panel>
  )
}

/* this person's machines */

export function Machines({ onClose }: { onClose: () => void }) {
  const { model, status, act, me } = useScreen()
  const when = useWhen()
  const { confirm, dialog } = useConfirm()
  const machines = useChat(model, (s) => s.machines)
  const waiting = useChat(model, (s) => s.waiting)
  const [invite, setInvite] = useState<Invite | null>(null)
  const here = status.team?.id === THIS_ENGINE
  const [busy, setBusy] = useState<string | null>(null)
  const run = async (key: string, what: () => Promise<unknown>) => {
    setBusy(key)
    await act(what)
    setBusy(null)
  }
  const real = machines.filter((m) => !m.recovery)
  useEffect(() => model.watch('machines'), [model])
  // Said once: whoever opens this list has seen them.
  const [fresh, setFresh] = useState<ReadonlySet<string>>(new Set())
  const news = machines.filter((m) => m.new).map((m) => m.id)
  const newest = news.join(' ')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the ids decide, not the array that holds them
  useEffect(() => {
    if (!newest) return
    setFresh((seen) => new Set([...seen, ...news]))
    void model.call('machine::seen').catch(() => {})
  }, [newest, model])
  // An invite works once: it is done with as soon as another machine asks or is in.
  const asking = `${waiting.length} ${real.length}`
  const askedBefore = useRef(asking)
  useEffect(() => {
    if (askedBefore.current !== asking) setInvite(null)
    askedBefore.current = asking
  }, [asking])
  const [pending, setPending] = useState<string | null>(null)
  const open = status.code_not_kept
  useEffect(() => {
    if (!open) return setPending(null)
    let stale = false
    model.call<{ recovery_code: string | null }>('recovery::pending').then(
      (p) => !stale && setPending(p.recovery_code),
      () => {},
    )
    return () => {
      stale = true
    }
  }, [open, model])
  const team = here ? null : (status.team?.id ?? null)
  const name = me?.name ?? status.team?.name
  const [address, setAddress] = useState<string | null>(null)
  useEffect(() => {
    let stale = false
    model.identity<TeamList>('team::get', at(team)).then(
      (t) => !stale && setAddress(addressForAccount(t, name)),
      // Without the list there is still the button, and the team says why it makes no invite.
      () => {},
    )
    return () => {
      stale = true
    }
  }, [model, team, name])
  const [refused, setRefused] = useState<string | null>(null)
  const code = machines.find((m) => m.recovery)
  return (
    <Panel onClose={onClose} title="Your machines">
      {dialog}
      {waiting.map((ask) => (
        <div className="tc-approve" key={ask.id}>
          <p>
            <strong>{ask.name}</strong> asks to open your chat. Let it in only if it is yours and shows this same code:
          </p>
          <p className="tc-code">{ask.code}</p>
          <div className="tc-panel__actions">
            <Button
              disabled={busy !== null}
              onClick={() => void run(ask.id, () => model.call('machine::approve', { id: ask.id, code: ask.code }))}
              size="sm"
              variant="primary"
            >
              {busy === ask.id ? 'Letting it in…' : 'Same code, let it in'}
            </Button>
            <Button
              disabled={busy !== null}
              onClick={async () => {
                const yes = await confirm({
                  title: `Turn ${ask.name} away?`,
                  description: 'It cannot open your chat, ask again, or start over in your name.',
                  confirmLabel: 'It is not mine',
                  tone: 'danger',
                })
                if (!yes) return
                await run('no', async () => {
                  await model.call('machine::dismiss', { id: ask.id })
                  setRefused(ask.name)
                })
              }}
              size="sm"
              variant="secondary"
            >
              Not mine
            </Button>
          </div>
        </div>
      ))}
      {refused ? (
        <StatusPanel
          detail="It cannot open your chat. If you did not make an invite for a machine of yours, somebody has one in your name: tell an admin of the team."
          headline={`${refused} was turned away`}
          icon={<Info size={16} />}
          variant="info"
        />
      ) : null}
      <Group title="Machines that read and write as you">
        <ul className="tc-people">
          {real.map((m) => (
            <li key={m.id}>
              <ListItem
                as="div"
                className="tc-person"
                description={m.this ? 'This machine' : `Since ${when.ago(m.added_at).replace(/^on /, '')}`}
                label={m.name}
                leading={
                  <Tile>
                    <Laptop size={16} />
                  </Tile>
                }
                trailing={fresh.has(m.id) ? <Badge variant="accent">New</Badge> : null}
              />
              {m.this ? null : (
                <IconButton
                  label={`Remove ${m.name}`}
                  onClick={async () => {
                    const yes = await confirm({
                      title: `Remove ${m.name}?`,
                      description:
                        'It is signed out of the chat, and deletes what it kept the next time it connects. New messages are locked with a key it does not have.',
                      confirmLabel: 'Remove machine',
                      tone: 'danger',
                    })
                    if (yes) await run(m.id, () => model.call('machine::remove', { id: m.id }))
                  }}
                  size="sm"
                >
                  <X size={16} />
                </IconButton>
              )}
            </li>
          ))}
        </ul>
        <p className="tc-panel__faint">
          A phone or a browser that opens this page is not one more machine: it uses {status.machine || 'this one'}.
          {fresh.size > 0 ? ' If you do not know one of these, remove it and make a new recovery code.' : ''}
        </p>
      </Group>
      <Group title="Add another machine">
        <p className="tc-panel__faint">
          {address
            ? 'You are here with an account. On the other machine, sign in with the same account and open Team chat: it finds the team by itself and shows the open channels. The private ones open when you let that machine in from this one. If it does not find the team, the team link leads there.'
            : 'Make an invite here, paste it in Team chat on the other machine, then let that machine in from this one.'}
        </p>
        {address ? (
          <CopyTextButton label="Copy team link" text={linkTo(address)} />
        ) : invite ? (
          <InviteText
            invite={invite}
            text="Only for a machine of yours: whoever has it can sign in as you. It works once. After that, a code shows here for you to compare."
          />
        ) : (
          <Button
            disabled={busy !== null || !status.online}
            onClick={() =>
              void run('invite', async () =>
                setInvite(
                  await model.identity<Invite>('member::invite', {
                    name,
                    ...at(team),
                  }),
                ),
              )
            }
            size="sm"
            variant="secondary"
          >
            <Laptop size={16} /> Make an invite for my machine
          </Button>
        )}
      </Group>
      <Group title="Recovery code">
        {pending ? (
          <RecoveryCode code={pending} onDone={() => act(() => model.keptRecovery())} />
        ) : (
          <>
            <p className="tc-panel__faint">
              {code && status.code_not_kept
                ? `Made ${when.ago(code.added_at)}, and you have not said that you saved it. It cannot be shown any more: if you do not have it, make a new one.`
                : code
                  ? `Made ${when.ago(code.added_at)}. It opens your chat on a new machine when you have no other left. If you lost it, make a new one: the old one stops working.`
                  : 'You have none. Without it, losing all your machines means losing your private messages.'}
            </p>
            <Button
              disabled={busy !== null || !status.online}
              onClick={async () => {
                const yes =
                  !code ||
                  (await confirm({
                    title: 'Make a new recovery code?',
                    description: 'The code you have now stops working.',
                    confirmLabel: 'Make a new code',
                  }))
                if (!yes) return
                await run('code', async () => {
                  const made = await model.call<{ recovery_code: string }>('recovery::renew')
                  model.showRecovery(made.recovery_code)
                })
              }}
              size="sm"
              variant="secondary"
            >
              <KeyRound size={16} /> {code ? 'Make a new code' : 'Make a recovery code'}
            </Button>
            {code && status.code_not_kept ? (
              <ActButton onAct={() => act(() => model.keptRecovery())} size="sm" variant="secondary">
                I have it
              </ActButton>
            ) : null}
          </>
        )}
      </Group>
      {here ? null : (
        <Group title="Leave the team on this machine">
          <p className="tc-panel__faint">
            Signs this machine out and deletes what it kept. Your other machines and what you wrote stay.
          </p>
          <Button
            onClick={async () => {
              const only = real.length === 1
              const yes = await confirm({
                title: 'Leave the team on this machine?',
                description: only
                  ? `This is your only machine. To read your private messages again you will need ${address ? 'your account' : 'a new invite'} and your recovery code.`
                  : address
                    ? 'To come back, open Team chat here and choose the team.'
                    : 'To come back you will need a new invite.',
                confirmLabel: 'Leave',
                tone: 'danger',
              })
              if (yes) await run('leave', () => model.call('team::leave'))
            }}
            size="sm"
            variant="secondary"
          >
            <LogOut size={16} /> Leave on this machine
          </Button>
        </Group>
      )}
    </Panel>
  )
}
