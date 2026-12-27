import { Button, IconButton, Input, StatusPanel, Switch, useConfirm } from '@iii-dev/console-ui'
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  BadgeCheck,
  Crown,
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
import { type FormEvent, type ReactNode, useEffect, useState } from 'react'
import { type Conversation, type Invite, type Person, THIS_ENGINE } from './api'
import { Avatar, useWhen } from './bits'
import { AddPeople, Field } from './dialogs'
import { Group, Invites, InviteText } from './invites'
import { useChat } from './model'
import { useScreen } from './screen'
import { RecoveryCode } from './setup'

function Panel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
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
  const { model, people, me, act, openPerson, status } = useScreen()
  const { confirm, dialog } = useConfirm()
  const [adding, setAdding] = useState(false)
  const [editing, setEditing] = useState(false)
  const channel = c.kind !== 'direct'
  const can = c.member && !c.archived && status.online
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
            <p className="tc-panel__text">
              {c.topic || 'Nobody has said what this channel is for yet.'}
            </p>
            <p className="tc-panel__faint">
              {c.kind === 'private'
                ? 'Private: only the people below can see it, and it is encrypted on your machines.'
                : 'Open: everyone on the team can read and join it. It is not encrypted on the server.'}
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
      {c.member ? (
        <label className="tc-switch">
          <span>
            <strong>Mute</strong>
            <small>No notices and no count, unless somebody names you.</small>
          </span>
          <Switch
            aria-label="Mute"
            checked={c.muted}
            onChange={(e) => {
              const muted = e.target.checked
              void act(() => model.call('conversation::mute', { conversation: c.id, muted }))
            }}
          />
        </label>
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
                    label={`Remove ${ref.display_name}`}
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
                      if (yes) await act(() => model.call('conversation::remove', { conversation: c.id, person: ref.name }))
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
      {channel && !c.main ? (
        <div className="tc-panel__actions">
          {c.member && !c.archived ? (
            <Button
              disabled={!status.online}
              onClick={async () => {
                const yes = await confirm({
                  title: `Leave #${c.title}?`,
                  description:
                    c.kind === 'private'
                      ? 'You will not see it any more, until somebody in it adds you again.'
                      : 'You can join again at any time.',
                  confirmLabel: 'Leave',
                })
                if (yes && (await act(() => model.call('conversation::leave', { conversation: c.id })))) onClose()
              }}
              size="sm"
              variant="secondary"
            >
              <LogOut size={16} /> Leave channel
            </Button>
          ) : null}
          {c.member ? (
            <Button
              disabled={!status.online}
              onClick={async () => {
                const yes =
                  c.archived ||
                  (await confirm({
                    title: `Archive #${c.title}?`,
                    description: 'Nobody can write in it until it is restored. What was said can still be read and found.',
                    confirmLabel: 'Archive',
                  }))
                if (yes) await change({ archived: !c.archived })
              }}
              size="sm"
              variant="secondary"
            >
              {c.archived ? <ArchiveRestore size={16} /> : <Archive size={16} />}
              {c.archived ? 'Restore channel' : 'Archive channel'}
            </Button>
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
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const payload = {
      ...(name !== c.title ? { name } : {}),
      ...(topic.trim() !== c.topic ? { topic: topic.trim() } : {}),
    }
    if (Object.keys(payload).length === 0 || (await onSave(payload))) onDone()
  }
  return (
    <form className="tc-form" onSubmit={submit}>
      <Field label="Name">
        {(id) => (
          <Input
            autoFocus
            id={id}
            maxLength={60}
            onChange={(next) => setName(next.toLowerCase().replace(/^#/, '').replace(/\s+/g, '-'))}
            value={name}
          />
        )}
      </Field>
      <Field label="What it is for">
        {(id) => <Input id={id} maxLength={250} onChange={setTopic} value={topic} />}
      </Field>
      <div className="tc-form__foot">
        <Button onClick={onDone} size="sm" type="button" variant="secondary">
          Cancel
        </Button>
        <Button disabled={!name.trim()} size="sm" type="submit" variant="primary">
          Save
        </Button>
      </div>
    </form>
  )
}

/* people */

function PersonRow({ person: p, onOpen }: { person: Person; onOpen: () => void }) {
  return (
    <button className="tc-person" onClick={onOpen} type="button">
      <Avatar person={p} size="sm" />
      <span className="tc-person__name">
        {p.display_name}
        {p.me ? ' (you)' : ''}
      </span>
      {p.admin ? <Crown aria-label="Admin" className="tc-row__mark" size={16} /> : null}
      {p.key_changed ? (
        <span className="tc-person__warn">
          <ShieldAlert size={16} /> key changed
        </span>
      ) : p.verified ? (
        <BadgeCheck aria-label="Verified" className="tc-row__mark" size={16} />
      ) : null}
      {!p.active ? <span className="tc-row__note">left the team</span> : !p.in_chat ? <span className="tc-row__note">not here yet</span> : null}
    </button>
  )
}

export function Team({ onClose }: { onClose: () => void }) {
  const { model, status, people, me, openPerson } = useScreen()
  const here = status.team?.id === THIS_ENGINE
  const active = people.filter((p) => p.active)
  const invites = here || me?.admin
  return (
    <Panel onClose={onClose} title="Team">
      {invites ? <Invites changed={active.length} model={model} server={here ? null : (status.team?.id ?? null)} /> : null}
      <Group title={`${active.length} ${active.length === 1 ? 'person' : 'people'}`}>
        <ul className="tc-people">
          {active.map((p) => (
            <li key={p.name}>
              <PersonRow onOpen={() => openPerson(p.name)} person={p} />
            </li>
          ))}
        </ul>
        {invites ? null : <p className="tc-panel__faint">An admin of the team can invite more people.</p>}
      </Group>
    </Panel>
  )
}

export function PersonPanel({ name, onClose }: { name: string; onClose: () => void }) {
  const { model, status, people, me, act, openDirect } = useScreen()
  const { confirm, dialog } = useConfirm()
  const p = people.find((x) => x.name === name)
  const [safety, setSafety] = useState<{ number: string } | null>(null)
  const inChat = p?.in_chat && !p.me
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
          <span>{!p.active ? 'Left the team' : p.admin ? 'Admin' : p.in_chat ? 'On the team' : 'Has not opened the chat yet'}</span>
        </div>
      </div>
      {p.active && (p.in_chat || p.me) ? (
        <div className="tc-panel__actions">
          <Button onClick={() => void act(() => openDirect(p.name))} size="sm" variant="primary">
            <MessageCircle size={16} /> {p.me ? 'Notes to yourself' : 'Message'}
          </Button>
        </div>
      ) : null}
      {p.active && !p.in_chat && !p.me ? (
        <p className="tc-panel__faint">
          Private messages are locked for {p.display_name}'s machines, so they need to open Team chat once before you can write
          to them. In open channels you can already mention them.
        </p>
      ) : null}
      {p.key_changed ? (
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
          detail={`This happens when ${p.display_name} lost every machine and started over. It would look the same if somebody took their place. Ask them, not in this chat.`}
          headline={`${p.display_name}'s security key changed`}
          variant="warn"
        />
      ) : null}
      {safety ? (
        <Group title="Safety number">
          <p className="tc-panel__faint">
            Compare it with {p.display_name} in person or on a call. When both of you see the same, nobody is in between.
          </p>
          <p className="tc-safety">{safety.number}</p>
          <label className="tc-switch">
            <span>
              <strong>
                {p.verified ? <ShieldCheck size={16} /> : null} {p.verified ? 'You compared it' : 'We compared it, and it is the same'}
              </strong>
            </span>
            <Switch
              aria-label="Compared"
              checked={p.verified}
              onChange={(e) => {
                const verified = e.target.checked
                void act(() => model.call('person::verify', { person: p.name, verified }))
              }}
            />
          </label>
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
  const recovery = useChat(model, (s) => s.recovery)
  const [invite, setInvite] = useState<Invite | null>(null)
  const here = status.team?.id === THIS_ENGINE
  const [busy, setBusy] = useState<string | null>(null)
  const run = async (key: string, what: () => Promise<unknown>) => {
    setBusy(key)
    await act(what)
    setBusy(null)
  }
  const real = machines.filter((m) => !m.recovery)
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
              {busy === ask.id ? 'Letting it in…' : 'The code is the same, let it in'}
            </Button>
            <Button
              disabled={busy !== null}
              onClick={() => void run('no', () => model.call('machine::dismiss', { id: ask.id }))}
              size="sm"
              variant="secondary"
            >
              Not mine
            </Button>
          </div>
        </div>
      ))}
      <Group title="They read and write as you">
        <ul className="tc-people">
          {real.map((m) => (
            <li key={m.id}>
              <span className="tc-person">
                <Laptop size={16} />
                <span className="tc-person__name">{m.name}</span>
                <span className="tc-row__note">{m.this ? 'this machine' : `since ${when.ago(m.added_at).replace(/^on /, '')}`}</span>
              </span>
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
      </Group>
      <Group title="Add another machine">
        <p className="tc-panel__faint">
          Make an invite here, paste it in Team chat on the other machine, then let that machine in from this one.
        </p>
        {invite ? (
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
                    name: me?.name ?? status.team?.name,
                    ...(here ? {} : { server: status.team?.id }),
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
        {recovery ? (
          <RecoveryCode code={recovery} onDone={() => model.setRecovery(null)} />
        ) : (
          <>
            <p className="tc-panel__faint">
              {code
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
                  model.setRecovery(made.recovery_code)
                })
              }}
              size="sm"
              variant="secondary"
            >
              <KeyRound size={16} /> {code ? 'Make a new code' : 'Make a recovery code'}
            </Button>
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
                  ? 'This is your only machine. To read your private messages again you will need a new invite and your recovery code.'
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
