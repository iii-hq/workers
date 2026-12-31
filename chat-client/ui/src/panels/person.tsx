import { Button, StatusPanel, useConfirm } from '@iii-dev/console-ui'
import { MessageCircle, ShieldAlert, ShieldCheck } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { THIS_ENGINE } from '../api'
import { ActButton, Avatar, SwitchRow } from '../bits'
import { Group } from '../invites'
import { useScreen } from '../screen'
import { Panel } from './panel'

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
