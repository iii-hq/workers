/** Everything before the chat opens: joining, keys, letting this machine in. */

import type { IconName, JSX } from '@iii-dev/native-ui'
import {
  Button,
  Card,
  Checkbox,
  Column,
  createEffect,
  createSignal,
  EmptyState,
  For,
  iii,
  on,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { act, call, type Found, say } from '../api'
import { reading, Tile } from '../parts'
import { keptRecovery, outside, postponeRecovery, recovery, refresh, setRecovery, status } from '../state'

function Step(props: { icon: IconName; title: string; words?: string | null; children?: JSX.Element }) {
  return (
    <Scroll weight={1}>
      <Column alignSelf="center" width={reading()} gap={16} padding={[28, 20]}>
        <Tile icon={props.icon} size={48} />
        <Text role="title">{props.title}</Text>
        <Show when={props.words}>
          <Text tone="secondary">{props.words}</Text>
        </Show>
        {props.children}
      </Column>
    </Scroll>
  )
}

/** One thing at a time, and then what the worker says it led to. */
function useBusy() {
  const [busy, setBusy] = createSignal(false)
  const run = async (what: () => Promise<unknown>) => {
    if (busy()) return
    setBusy(true)
    await act(what)
    await refresh()
    setBusy(false)
  }
  return { busy, run }
}

function RecoveryCode(props: { code: string }) {
  const [saved, setSaved] = createSignal(false)
  return (
    <Step
      icon="key-round"
      title="Save your recovery code"
      words="Your private messages are locked for your machines, and nobody else can open them, not even the team's server. If you lose all your machines, this code is the only way back to them. Once you tap Done it is not shown again."
    >
      <Card gap={12}>
        <Text testTag="recovery-code" role="code" selectable>
          {props.code}
        </Text>
        <Button
          testTag="copy-code"
          icon="copy"
          onPress={() =>
            void act(async () => {
              await iii.clipboard.writeText(props.code)
              iii.ui.toast('Copied', 'success')
            })
          }
        >
          Copy
        </Button>
      </Card>
      <Checkbox testTag="saved" checked={saved()} onChange={setSaved}>
        I saved it where I keep my passwords
      </Checkbox>
      <Row gap={8} align="center">
        <Button testTag="done" kind="primary" enabled={saved()} onPress={() => void keptRecovery()}>
          Done
        </Button>
        <Button testTag="later" kind="ghost" onPress={postponeRecovery}>
          Do it later
        </Button>
      </Row>
    </Step>
  )
}

function Invite(props: { hint: string }) {
  const [invite, setInvite] = createSignal('')
  const [name, setName] = createSignal('')
  const { busy, run } = useBusy()
  // An invite that lets in whoever has it: they say their name.
  const named = () => /(#|%23)idl_/.test(invite())
  const ready = () => invite().trim() !== '' && (!named() || name().trim() !== '')
  const join = async () => {
    if (!ready()) return
    const how = named() ? { invite: invite().trim(), name: name().trim() } : { invite: invite().trim() }
    await run(() => call('team::join', how, 90_000))
  }
  return (
    <Column gap={12}>
      <TextField
        testTag="invite"
        label="Your invite, or the team link"
        hint={props.hint}
        keyboard="url"
        placeholder="wss://team.example.com#idi_…"
        value={invite()}
        onChange={setInvite}
        onSubmit={() => void join()}
      />
      <TextField
        testTag="join-name"
        label="Your name on the team"
        hint="One word. It signs what you write and cannot change later."
        visible={named()}
        value={name()}
        onChange={setName}
        onSubmit={() => void join()}
      />
      <Button
        testTag="join-team"
        kind="primary"
        loading={busy()}
        enabled={!busy() && ready()}
        onPress={() => void join()}
      >
        Join
      </Button>
    </Column>
  )
}

/** The teams that this person's account leads to. Those they are on from another machine open by themselves. */
function FindTeam() {
  const [found, setFound] = createSignal<Found | null>(null)
  const [looking, setLooking] = createSignal(false)
  const [failed, setFailed] = createSignal<string | null>(null)
  const [invited, setInvited] = createSignal(false)
  const { busy, run } = useBusy()
  const look = async () => {
    if (looking()) return
    setLooking(true)
    try {
      setFound(await call<Found>('team::find', {}, 90_000))
      setFailed(null)
    } catch (error) {
      setFailed(say(error))
      // What was found stays, and an invite leads there, too. Whether they are signed in is not known now.
      setFound((before) => ({ teams: before?.teams ?? [], opened: 0, sign_in: false }))
    }
    setLooking(false)
    if (found()?.opened) await refresh()
  }
  // Signing in happens elsewhere, and whoever did it comes back here.
  createEffect(
    on(
      () => iii.env.visible,
      (here) => here && void look(),
    ),
  )
  const teams = () => found()?.teams ?? []
  const opening = () => !!found()?.opened
  const nothing = () => !!found() && !found()?.sign_in && !opening() && teams().length === 0
  return (
    <Step
      icon="messages-square"
      title="Join your team's chat"
      words="Channels, direct messages and files, only for your team, on a server that is yours."
    >
      <Show when={opening() || (looking() && teams().length === 0)}>
        <Row testTag="looking" gap={10} align="center">
          <Spinner />
          <Text tone="muted" weight={1}>
            {opening() ? 'You are on it already. Opening your chat…' : 'Looking for your team…'}
          </Text>
        </Row>
      </Show>
      <Show when={teams().length > 0}>
        <Column gap={8}>
          <For each={teams()}>
            {(team) => (
              <Card testTag={`team-${team.id}`} padding={[10, 12]}>
                <Row gap={12} align="center">
                  <Tile icon="users" />
                  <Column gap={2} weight={1}>
                    <Text role="strong">{team.computer}</Text>
                    <Text role="small" tone="muted">
                      {team.name ? `You are @${team.name} there` : team.id}
                    </Text>
                  </Column>
                  <Button
                    testTag={`join-${team.id}`}
                    small
                    kind="primary"
                    enabled={!busy()}
                    onPress={() => void run(() => call('team::join', { invite: team.address }, 90_000))}
                  >
                    {team.name ? 'Open' : 'Join'}
                  </Button>
                </Row>
              </Card>
            )}
          </For>
          <Text role="small" tone="muted" visible={teams().some((team) => !team.name)}>
            {`Your account opens ${teams().length === 1 ? 'this computer' : 'these computers'}. On the team, its people see your name and picture.`}
          </Text>
        </Column>
      </Show>
      <Show when={found()?.sign_in && !looking()}>
        <StatusPanel
          testTag="sign-in"
          variant="info"
          icon="cloud"
          headline="Sign in to iii cloud"
          detail="Open iii cloud in this Home, sign in, and come back: your team shows up here. If you are on it already, your chat opens by itself."
        />
      </Show>
      <Show when={(nothing() || failed()) && !looking()}>
        <Text testTag="no-team-found" tone="muted">
          {failed()
            ? `Your team could not be looked up now. ${failed()}`
            : "No team found by your account. Whoever runs your team's computer can give your iii cloud account access to it, or send you an invite."}
        </Text>
      </Show>
      <Show when={(nothing() || failed() || found()?.sign_in) && !looking()}>
        <Button testTag="look-again" icon="refresh-cw" onPress={() => void look()}>
          Look again
        </Button>
      </Show>
      <Show
        when={nothing() || invited()}
        fallback={
          <Button testTag="have-invite" kind="ghost" visible={!opening()} onPress={() => setInvited(true)}>
            I have an invite
          </Button>
        }
      >
        <Invite hint="Whoever set the team up, or an admin, sends you one." />
      </Show>
    </Step>
  )
}

function NewMachine() {
  const [code, setCode] = createSignal('')
  const { busy, run } = useBusy()
  return (
    <Step
      icon="laptop"
      title="Let this machine in"
      words={`You already use the chat on another machine. Open Team chat there: it says that “${status()?.machine}” asks to come in. See that it shows this same code, and let this machine in.`}
    >
      <Show
        when={status()?.pairing_code}
        fallback={
          <Text tone="muted">The team's server cannot be reached now. This goes on by itself when it can.</Text>
        }
      >
        <Card>
          <Text testTag="pairing-code" role="display">
            {status()?.pairing_code}
          </Text>
        </Card>
      </Show>
      <Button testTag="ask-again" enabled={!busy()} onPress={() => void run(() => call('setup::ask-again'))}>
        Ask again
      </Button>
      <TextField
        testTag="recovery"
        label="Or use your recovery code"
        hint="Capital letters and spaces do not matter."
        autocorrect={false}
        value={code()}
        onChange={setCode}
      />
      <Button
        testTag="recover"
        loading={busy()}
        enabled={!busy() && code().trim() !== ''}
        onPress={() => void run(() => call('setup::recover', { recovery_code: code() }))}
      >
        Open my chat
      </Button>
      <Text role="small" tone="muted">
        With neither of them you can start over, without your old private messages, in Team chat in the ADE of this
        machine.
      </Text>
      <Button
        testTag="leave-team"
        kind="ghost"
        enabled={!busy()}
        onPress={() => void run(() => call('team::leave', {}, 60_000))}
      >
        This is not me, leave
      </Button>
    </Step>
  )
}

/** The ways in, over the open channels that this machine shows already. */
export function LetInPage() {
  const page = usePage()
  createEffect(() => {
    if (!outside()) void page.pop()
  })
  return (
    <Page testTag="let-in-page" title="Team chat">
      <NewMachine />
    </Page>
  )
}

export function Setup() {
  const { busy, run } = useBusy()
  const team = () => (status()?.team?.host ? `${status()?.team?.host}'s team` : 'the team')
  const stage = () => status()?.stage
  const error = () => status()?.error
  const is = (...stages: string[]) => stages.includes(stage() ?? '')
  const onHost = () => ['HOST_IS_OFF', 'NO_TEAM_HERE'].includes(error()?.code ?? '')
  return (
    <Show when={!recovery()} fallback={<RecoveryCode code={recovery() ?? ''} />}>
      <Show when={is('starting', 'connecting')}>
        <EmptyState
          testTag="connecting"
          icon="message-circle"
          title={stage() === 'connecting' ? `Connecting to ${team()}…` : 'Opening the chat…'}
          actions={<Spinner />}
        />
      </Show>
      <Show when={is('no_team')}>
        <FindTeam />
      </Show>
      <Show when={is('choose_team')}>
        <Step
          icon="users"
          title="Which team?"
          words="This machine is on more than one team. The chat shows one at a time."
        >
          <For each={status()?.teams ?? []}>
            {(t) => (
              <Button enabled={!busy()} onPress={() => void run(() => call('team::use', { team: t.id }))}>
                {`${t.host ? `${t.host}'s team` : t.id} as ${t.name}`}
              </Button>
            )}
          </For>
        </Step>
      </Show>
      <Show when={is('new_person')}>
        <Step
          icon="messages-square"
          title={`Welcome, ${status()?.me?.display_name ?? ''}`}
          words={`You are joining ${team()}. Channels are open to the team; direct messages and private channels are encrypted on your machines, so only the people in them can read them.`}
        >
          <Button
            testTag="start"
            kind="primary"
            loading={busy()}
            enabled={!busy() && !!status()?.online}
            onPress={() =>
              void run(async () =>
                setRecovery((await call<{ recovery_code: string }>('setup::create', {}, 60_000)).recovery_code),
              )
            }
          >
            Start chatting
          </Button>
        </Step>
      </Show>
      <Show when={is('new_machine')}>
        <NewMachine />
      </Show>
      <Show when={is('refused')}>
        <Step
          icon="shield-off"
          title="This machine was turned away"
          words={`On another machine of @${status()?.me?.name ?? status()?.team?.name ?? ''} somebody pressed “Not mine”. This one cannot open that person's chat, nor start over in their name. If that was a mistake, leave here and join again. If you came with an account, sign out of it on this machine and sign in again first. If you came with an invite, make a new one on the other machine.`}
        >
          <Button
            testTag="leave-team"
            kind="primary"
            enabled={!busy()}
            onPress={() => void run(() => call('team::leave'))}
          >
            Leave the team on this machine
          </Button>
        </Step>
      </Show>
      <Show when={is('removed', 'started_over')}>
        <Step
          icon="laptop"
          title={
            stage() === 'removed' ? 'This machine was removed from your chat' : 'You started over on another machine'
          }
          words={
            stage() === 'removed'
              ? 'One of your other machines, or an admin, signed it out, and what it had kept was deleted. If that was a mistake, it can ask to come in again.'
              : "The chat was set up again under your name, with new keys. If that was not you, tell your team's admin now: somebody else may be using your name."
          }
        >
          <Button
            testTag="come-back"
            kind="primary"
            enabled={!busy()}
            onPress={() => void run(() => call('setup::come-back'))}
          >
            {stage() === 'removed' ? 'Ask to come in again' : 'It was me, continue'}
          </Button>
        </Step>
      </Show>
      <Show when={is('blocked')}>
        <Show
          when={error()?.code === 'NOT_A_MEMBER'}
          fallback={
            <Step
              icon={onHost() ? 'server' : 'circle-alert'}
              title={onHost() ? "The team's chat lives on this machine" : 'The chat cannot be opened'}
            >
              <StatusPanel
                testTag="blocked"
                variant={onHost() ? 'info' : 'warn'}
                headline={
                  onHost()
                    ? 'Set the team up and invite people in Team chat, in the ADE of this machine.'
                    : (error()?.message ?? 'Something is missing.')
                }
                detail={onHost() ? 'People chat from their own machines.' : 'It is tried again every few seconds.'}
              />
            </Step>
          }
        >
          <Step
            icon="users"
            title="You are not on this team any more"
            words="Somebody removed you, or this machine, from it. If that was a mistake, ask an admin for a new invite under the same name: your channels, messages and keys are still here."
          >
            <Invite hint="An admin makes one in Team chat, under Team." />
          </Step>
        </Show>
      </Show>
    </Show>
  )
}
