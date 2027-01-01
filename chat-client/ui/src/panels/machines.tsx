import { Badge, Button, IconButton, ListItem, StatusPanel, useConfirm } from '@iii-dev/console-ui'
import { Info, KeyRound, Laptop, LogOut, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { type Invite, THIS_ENGINE } from '../api'
import { ActButton, CopyTextButton, Tile, useWhen } from '../bits'
import { Group, InviteText } from '../invites'
import { useChat } from '../model'
import { useScreen } from '../screen'
import { RecoveryCode } from '../setup'
import { addressForAccount, at, linkTo, type TeamList } from '../team'
import { Panel } from './panel'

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
