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
  const [name, setName] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  /** The link for everybody: whoever joins with it says who they are. */
  const asksName = () => /(#|%23)idl_/.test(invite())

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
      await kanban.join(invite().trim(), asksName() ? name().trim() : undefined)
      setInvite('')
      await readRemote()
      void switchBoard('team')
      toast('You are on the team', 'success')
      iii.nav.popToRoot()
    }, "Couldn't join")

  /** Without a name it is for everybody who gets it. */
  const send = async (name: string | null, of: Which) => {
    const text = await kanban.invite(name, of)
    await read()
    const how = await handOver(
      text,
      name ? `Invite for ${name}` : 'Invite link',
      name
        ? `Send it privately: whoever opens it first is ${name}. It works once and is not shown again.`
        : 'Whoever has it can join, for a week: post it only where your team reads. It is not shown again.',
    )
    if (how === 0) return
    // Dismissed too: it is not shown again, and the clipboard is where it can still be found.
    await iii.clipboard.writeText(text)
    toast(name ? `Copied the invite for ${name}` : 'Copied the invite link')
  }

  /** Shares it, or answers what else was picked: 1 is to copy it. */
  const handOver = async (text: string, title: string, subtitle: string) => {
    const how = await iii.ui.actionMenu(null, {
      title,
      subtitle,
      actions: [
        { label: 'Share', icon: 'share-2' },
        { label: 'Copy', icon: 'copy' },
      ],
    })
    if (how === 0) await iii.share({ text, title: 'Kanban invite' })
    return how
  }

  const giveLink = async (link: string) => {
    const how = await handOver(
      link,
      'Team link',
      'For everybody who has an account on that server. It has no secret in it. In this app it is pasted under Team.',
    )
    if (how !== 1) return
    await iii.clipboard.writeText(link)
    toast('Copied the team link')
  }

  const inviteSomebody = async (of: Which) => {
    const whom = await iii.ui.actionMenu(null, {
      title: 'Invite',
      actions: [
        { label: 'Link for everybody', icon: 'link' },
        { label: 'One person by name', icon: 'user-plus' },
      ],
    })
    if (whom === 0) return void (await run(() => send(null, of), "Couldn't make the invite"))
    if (whom !== 1) return
    const name = await iii.ui.prompt({
      title: 'Invite',
      message: 'Their name, in one word. It signs what they write and cannot change later. The invite works once.',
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

  const turnOff = async (of: Which, id: string) => {
    const yes = await iii.ui.confirm({
      title: 'Turn off this invite link?',
      message: 'Nobody else joins with it. Who joined already stays.',
      confirm: 'Turn it off',
      destructive: true,
    })
    if (yes)
      await run(async () => setPeople({ of, list: await kanban.removeMember(id, of) }), "Couldn't turn off the link")
  }

  const remove = async (of: Which, who: string, name: string, member: boolean) => {
    const yes = await iii.ui.confirm(
      member
        ? {
            title: `Remove ${name}?`,
            message:
              'Their machines lose this board and everything else the team shares on that engine, such as its chat. Invite links stop working too, since they may have one. What they wrote stays.',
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
                Paste the link somebody on the team sent you, or only the address if the team knows your account. Your
                board here stays as it is.
              </Text>
              <TextField
                testTag="invite"
                label="Invite"
                value={invite()}
                onChange={setInvite}
                placeholder="https://…/#…"
                keyboard="url"
                imeAction="done"
              />
              <TextField
                testTag="join-name"
                label="Your name on the team"
                visible={asksName()}
                value={name()}
                onChange={setName}
                placeholder="One word, such as ana"
                imeAction="done"
              />
              <Text role="small" tone="faint" visible={asksName()}>
                It signs what you write and cannot change later. Left empty, it is the name of the user on your engine’s
                computer.
              </Text>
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
                    testTag="team-link"
                    small
                    icon="link"
                    visible={Boolean(p().list.link)}
                    onPress={() => void giveLink(p().list.link ?? '')}
                  >
                    Team link
                  </Button>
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
                      testTag={open.anyone ? 'invite-link' : `invited:${open.name}`}
                      title={open.anyone ? 'Invite link' : open.name}
                      subtitle={
                        open.anyone
                          ? `${open.used ? `${open.used} joined, open` : 'Open'} until ${shortDate(open.expires_at) ?? 'it is turned off'}`
                          : `Invited, until ${shortDate(open.expires_at) ?? 'it is used'}`
                      }
                      leading={<Icon name={open.anyone ? 'link' : 'mail'} size={18} tone="faint" />}
                      trailing={
                        <IconButton
                          icon="x"
                          testTag={open.anyone ? 'turn-off-link' : `take-back:${open.name}`}
                          label={open.anyone ? 'Turn off this invite link' : `Take back the invite for ${open.name}`}
                          visible={p().list.admin}
                          enabled={online() && !busy()}
                          onPress={() =>
                            void (open.anyone ? turnOff(p().of, open.id) : remove(p().of, open.id, open.name, false))
                          }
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
