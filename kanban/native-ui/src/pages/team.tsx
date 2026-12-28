/**
 * Working with others: joining a team with the invite somebody sent, who is
 * on it, inviting and removing. Opening this machine's board to a team and
 * moving projects to it stay in the console.
 */

import {
  Button,
  Card,
  Column,
  createEffect,
  createSignal,
  For,
  Icon,
  IconButton,
  iii,
  ListRow,
  on,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  StatusDot,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { kanban, type People, type Person, type Which } from '../api'
import { which } from '../boards'
import { shortDate } from '../format'
import { online, readable, readRemote, remote, switchBoard, toast } from '../state'
import { EDGE } from '../ui'

const about = (p: Person) =>
  [
    p.host ? 'Has the board' : p.active ? (p.admin ? 'Admin' : '') : 'Left the team',
    p.active && !p.connected ? 'away' : '',
  ]
    .filter(Boolean)
    .join(' · ') || 'Here now'

export function TeamPage() {
  const [people, setPeople] = createSignal<{ of: Which; list: People } | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [invite, setInvite] = createSignal('')
  const [busy, setBusy] = createSignal(false)

  let asked = 0
  /** The people of the board on screen or, when only oneself is on that one, of the team's. */
  const read = async () => {
    const ask = ++asked
    const there = !!remote()?.connected
    if (which() === 'team' && !there) return void setPeople(null)
    try {
      let of = which()
      let list = await kanban.people(of)
      if (!list.team && there) {
        of = 'team'
        list = await kanban.people(of)
      }
      if (ask !== asked) return
      setPeople({ of, list })
      setError(null)
    } catch (err) {
      if (ask === asked) setError(readable(err))
    }
  }
  onMount(() => void readRemote())
  createEffect(
    on(
      () => [remote()?.connected, which()],
      () => void read(),
    ),
  )

  /** One thing at a time; a failure says why. */
  const run = async (work: () => Promise<unknown>, failure: string) => {
    if (busy()) return
    if (!online()) return toast('The engine is not connected', 'error')
    setBusy(true)
    try {
      await work()
    } catch (err) {
      toast(`${failure}: ${readable(err)}`, 'error')
    } finally {
      setBusy(false)
    }
  }

  /** The board that is open is of a team this machine is not on any more: an invite replaces it. */
  const removed = () => remote()?.code === 'NOT_A_MEMBER'
  const joins = () => (!remote() && !people()?.list.team) || removed()

  const join = () =>
    run(async () => {
      await kanban.join(invite().trim())
      setInvite('')
      await readRemote()
      void switchBoard('team')
      toast('You are on the team', 'success')
      iii.nav.popToRoot()
    }, "Couldn't join")

  const send = async (name: string, of: Which) => {
    const text = await kanban.invite(name, of)
    await read()
    const how = await iii.ui.actionMenu(null, {
      title: `Invite for ${name}`,
      subtitle: `Send it privately: whoever opens it first is ${name}. It works once and is not shown again.`,
      actions: [
        { label: 'Share', icon: 'share-2' },
        { label: 'Copy', icon: 'copy' },
      ],
    })
    if (how === 0) await iii.share({ text, title: 'Kanban invite' })
    else {
      // Dismissed too: it is not shown again, and the clipboard is where it can still be found.
      await iii.clipboard.writeText(text)
      toast(`Copied the invite for ${name}`)
    }
  }

  const inviteSomebody = async (of: Which) => {
    const name = await iii.ui.prompt({
      title: 'Invite',
      message: 'Their name, in one word. It signs what they write and cannot change later.',
      placeholder: 'bruno',
      confirm: 'Make an invite',
    })
    const who = name?.trim()
    if (!who) return
    // Whoever uses an invite with somebody's name is that person.
    const taken = people()?.list.people.find((p) => !p.host && p.name.toLowerCase() === who.toLowerCase())
    if (
      taken &&
      !(await iii.ui.confirm({
        title: taken.active ? `Invite one more machine of ${taken.label}?` : `Invite ${taken.label} back?`,
        message: `${taken.label} ${taken.active ? 'is on the team already' : 'was on the team'}: whoever uses this invite is them. Somebody new needs another name.`,
        confirm: 'Make an invite',
      }))
    )
      return
    await run(() => send(who, of), "Couldn't make the invite")
  }

  const remove = async (of: Which, who: string, name: string, member: boolean) => {
    const yes = await iii.ui.confirm(
      member
        ? {
            title: `Remove ${name}?`,
            message:
              'Their machines lose this board and everything else the team shares on that engine, such as its chat. What they wrote stays.',
            confirm: 'Remove',
            destructive: true,
          }
        : { title: `Take back the invite for ${name}?`, confirm: 'Take it back', destructive: true },
    )
    if (!yes) return
    await run(async () => {
      const list = await kanban.removeMember(who, of)
      setPeople({ of, list })
    }, `Couldn't remove ${name}`)
  }

  return (
    <Page testTag="team" title="Team">
      <Scroll>
        <Column gap={16} padding={[12, EDGE]}>
          <Show when={remote()}>
            {(r: () => NonNullable<ReturnType<typeof remote>>) => (
              <Card testTag="team-board" gap={6}>
                <Row gap={8}>
                  <StatusDot tone={r().connected ? 'ok' : 'alert'} />
                  <Text role="strong" weight={1}>
                    {r().host}
                  </Text>
                  <Text role="small" tone="muted">
                    {r().connected ? `You are ${r().user}` : r().error ? 'Not available' : 'Connecting…'}
                  </Text>
                </Row>
                <Text role="small" tone="muted" visible={!!r().error}>
                  {r().error ?? ''}
                </Text>
              </Card>
            )}
          </Show>
          <Show when={joins()}>
            <Column gap={8}>
              <Text role="strong">Join a team</Text>
              <Text role="small" tone="muted">
                Paste the invite somebody on the team sent you, or only the address if the team knows your account. Your
                board here stays as it is.
              </Text>
              <TextField
                testTag="invite"
                label="Invite"
                value={invite()}
                onChange={setInvite}
                placeholder="wss://…#…"
                keyboard="url"
                imeAction="done"
              />
              <Button
                testTag="join"
                kind="primary"
                loading={busy()}
                enabled={online() && !busy() && invite().trim().length > 0}
                onPress={() => void join()}
              >
                Join
              </Button>
              <Text role="small" tone="faint">
                To share the board of this machine instead, open Kanban in the console.
              </Text>
            </Column>
          </Show>
          <Show when={error()}>
            {(message: () => string) => (
              <StatusPanel
                testTag="team-error"
                variant="alert"
                headline="Couldn't read who is on the team"
                detail={message()}
                action={
                  <Button small enabled={online()} onPress={() => void read()}>
                    Retry
                  </Button>
                }
              />
            )}
          </Show>
          <Show when={people()?.list.team ? people() : null}>
            {(p: () => { of: Which; list: People }) => (
              <Column gap={4}>
                <Row gap={8}>
                  <Text role="strong" weight={1}>
                    People
                  </Text>
                  <Button
                    testTag="invite-somebody"
                    small
                    icon="user-plus"
                    visible={p().list.admin}
                    enabled={online() && !busy()}
                    onPress={() => void inviteSomebody(p().of)}
                  >
                    Invite
                  </Button>
                </Row>
                <For each={p().list.people}>
                  {(person) => (
                    <ListRow
                      testTag={`person:${person.name}`}
                      title={person.you ? `${person.label} (you)` : person.label}
                      subtitle={about(person)}
                      leading={<Icon name="user-round" size={18} tone={person.active ? 'secondary' : 'faint'} />}
                      trailing={
                        <IconButton
                          testTag={`remove:${person.name}`}
                          icon="x"
                          label={`Remove ${person.label}`}
                          visible={p().list.admin && person.active && !person.host && !person.you}
                          enabled={online() && !busy()}
                          onPress={() => void remove(p().of, person.name, person.label, true)}
                        />
                      }
                    />
                  )}
                </For>
                <For each={p().list.invites}>
                  {(open) => (
                    <ListRow
                      testTag={`invited:${open.name}`}
                      title={open.name}
                      subtitle={`Invited, until ${shortDate(open.expires_at) ?? 'it is used'}`}
                      leading={<Icon name="mail" size={18} tone="faint" />}
                      trailing={
                        <IconButton
                          icon="x"
                          label={`Take back the invite for ${open.name}`}
                          visible={p().list.admin}
                          enabled={online() && !busy()}
                          onPress={() => void remove(p().of, open.id, open.name, false)}
                        />
                      }
                    />
                  )}
                </For>
              </Column>
            )}
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}
