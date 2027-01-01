import { Button, Input, StatusPanel, uiClasses, useConfirm } from '@iii-dev/console-ui'
import { Clock, Hash, Lock, MessageCircle, Moon, PenLine, ShieldAlert, ShieldCheck } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { type Person, THIS_ENGINE } from '../api'
import { ActButton, SwitchRow } from '../bits'
import { Glyph } from '../custom'
import { Field, Foot, FormDialog, useSubmit } from '../form'
import { Group } from '../invites'
import { useAbout } from '../own'
import { inCommon, untilWords } from '../people'
import { PresentFace } from '../presence'
import { useScreen } from '../screen'
import { Panel } from './panel'

/** Under their name: what they do on the team, else how they stand to it. */
function doing(p: Person): string {
  if (!p.active) return 'Left the team'
  if (p.title) return p.admin ? `${p.title} · Admin` : p.title
  if (p.admin) return 'Admin'
  return p.in_chat ? 'On the team' : 'Has not opened the chat yet'
}

function EditTitle({ title, onClose }: { title: string; onClose: () => void }) {
  const { model } = useScreen()
  const [text, setText] = useState(title)
  const { busy, error, submit } = useSubmit(onClose)
  return (
    <FormDialog
      onClose={onClose}
      onSubmit={submit(() => model.call('person::set-profile', { title: text.trim() }))}
      title="Edit your profile"
    >
      <Field
        hint="Your team sees it under your name, with the time where you are. Your team's server sees both."
        label="Title"
      >
        {(id) => (
          <Input
            autoFocus
            id={id}
            maxLength={100}
            onChange={setText}
            placeholder="What do you do on the team?"
            value={text}
          />
        )}
      </Field>
      <Foot
        busy={busy}
        busyLabel="Saving…"
        disabled={text.trim() === title}
        error={error}
        label="Save"
        onCancel={onClose}
      />
    </FormDialog>
  )
}

export function PersonPanel({ name, onClose }: { name: string; onClose: () => void }) {
  const { model, status, people, me, act, conversations, openConversation, openDirect, outside } = useScreen()
  const { confirm, dialog } = useConfirm()
  const p = people.find((x) => x.name === name)
  const about = useAbout(p?.active && !outside ? p : undefined)
  const [editing, setEditing] = useState(false)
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
  const common = p.me ? [] : inCommon(conversations, p.name)
  const facts = [
    p.status
      ? {
          key: 'status',
          icon: (
            <span aria-hidden>
              <Glyph emoji={p.status.emoji} />
            </span>
          ),
          words: untilWords(p.status.text, about?.status_until),
        }
      : null,
    about?.there && !p.me
      ? { key: 'time', icon: <Clock aria-hidden size={16} />, words: `${about.there} there` }
      : null,
    p.paused
      ? {
          key: 'paused',
          icon: <Moon aria-hidden size={16} />,
          words: `${p.me ? 'You have' : 'Has'} paused notifications${about?.paused_until ? ` until ${about.paused_until}` : ''}`,
        }
      : null,
  ].filter((fact) => fact !== null)
  return (
    <Panel onClose={onClose} title={p.display_name}>
      {dialog}
      <div className="tc-card">
        <PresentFace person={p} size="lg" />
        <div>
          <strong>{p.display_name}</strong>
          <span>@{p.name}</span>
          <span>{doing(p)}</span>
        </div>
      </div>
      {facts.length > 0 ? (
        <div className="tc-facts">
          {facts.map(({ key, icon, words }) => (
            <p key={key}>
              {icon} {words}
            </p>
          ))}
        </div>
      ) : null}
      {p.active && (p.in_chat || p.me) && !outside ? (
        <div className="tc-panel__actions">
          {p.me && status.can.people ? (
            <Button onClick={() => setEditing(true)} size="sm" variant="secondary">
              <PenLine size={16} /> Edit
            </Button>
          ) : null}
          <ActButton
            onAct={() => act(() => openDirect(p.name))}
            size="sm"
            variant={p.me && status.can.people ? 'secondary' : 'primary'}
          >
            <MessageCircle size={16} /> {p.me ? 'Notes to yourself' : 'Message'}
          </ActButton>
        </div>
      ) : null}
      {editing ? <EditTitle onClose={() => setEditing(false)} title={p.title ?? ''} /> : null}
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
      {common.length > 0 ? (
        <Group title="Conversations in common">
          <div className={`${uiClasses.tree} tc-common`}>
            {common.map((c) => (
              <button
                className={`${uiClasses.treeItem} tc-row`}
                key={c.id}
                onClick={() => openConversation(c.id)}
                type="button"
              >
                <span className={uiClasses.treeItemIcon}>
                  {c.kind === 'private' ? <Lock size={16} /> : <Hash size={16} />}
                </span>
                <span className={uiClasses.treeItemLabel}>{c.title}</span>
              </button>
            ))}
          </div>
        </Group>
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
