import {
  Button,
  Checkbox,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  iii,
  type JsonObject,
  Page,
  Scroll,
  Show,
  Switch,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation, Person } from '../api'
import { act, call } from '../api'
import { conversation, openWith, people, readLists, setOpen } from '../state'

const why = (p: Person) => (!p.in_chat ? 'has not opened the chat yet' : p.key_changed ? 'security key changed' : null)

function PeoplePicker(props: { chosen: string[]; onChange: (names: string[]) => void }) {
  const others = createMemo(() => people().filter((p) => p.active && !p.me))
  return (
    <Show
      when={others().length > 0}
      fallback={
        <EmptyState
          icon="users"
          title="Nobody else is here yet"
          description="An admin invites people in Team chat, in the ADE."
        />
      }
    >
      <Column gap={4}>
        <For each={others()}>
          {(p) => (
            <Checkbox
              testTag={`person-${p.name}`}
              enabled={!why(p)}
              checked={props.chosen.includes(p.name)}
              onChange={(on) =>
                props.onChange(on ? [...props.chosen, p.name] : props.chosen.filter((n) => n !== p.name))
              }
            >
              {why(p) ? `${p.display_name} (${why(p)})` : p.display_name}
            </Checkbox>
          )}
        </For>
      </Column>
    </Show>
  )
}

export function DirectPage() {
  const page = usePage()
  const [chosen, setChosen] = createSignal<string[]>([])
  const [busy, setBusy] = createSignal(false)
  const begin = async () => {
    setBusy(true)
    if (await openWith(chosen())) void page.pop()
    setBusy(false)
  }
  return (
    <Page testTag="direct" title="New direct message">
      <Scroll weight={1}>
        <Column gap={16} padding={[16, 20]}>
          <Text tone="secondary">Only the people in it can read it. One person, or a few.</Text>
          <PeoplePicker chosen={chosen()} onChange={setChosen} />
          <Button
            testTag="begin"
            kind="primary"
            loading={busy()}
            enabled={!busy() && chosen().length > 0}
            onPress={() => void begin()}
          >
            Start
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

export function ChannelPage() {
  const page = usePage()
  const [name, setName] = createSignal('')
  const [topic, setTopic] = createSignal('')
  const [secret, setSecret] = createSignal(false)
  const [chosen, setChosen] = createSignal<string[]>([])
  const [busy, setBusy] = createSignal(false)
  const create = async () => {
    setBusy(true)
    const made = await act(async () => {
      const c = await call<Conversation>('conversation::create', {
        // As the ADE's page writes it.
        name: name().trim().toLowerCase().replace(/\s+/g, '-'),
        topic: topic().trim(),
        private: secret(),
        people: chosen(),
      })
      await readLists()
      setOpen(c.id)
    })
    setBusy(false)
    if (made) void page.pop()
  }
  return (
    <Page testTag="channel" title="New channel">
      <Scroll weight={1}>
        <Column gap={16} padding={[16, 20]}>
          <TextField
            testTag="name"
            label="Name"
            placeholder="releases"
            autocorrect={false}
            value={name()}
            onChange={setName}
          />
          <TextField testTag="topic" label="What it is for (optional)" value={topic()} onChange={setTopic} />
          <Switch testTag="private" checked={secret()} onChange={setSecret} a11yLabel="Private" label="Private" />
          <Text role="small" tone="muted">
            {secret()
              ? 'Only the people you add can see it, and it is encrypted. This cannot be changed later.'
              : 'Everyone on the team can find it and join.'}
          </Text>
          <PeoplePicker chosen={chosen()} onChange={setChosen} />
          <Button
            testTag="create"
            kind="primary"
            loading={busy()}
            enabled={!busy() && name().trim() !== ''}
            onPress={() => void create()}
          >
            Create channel
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

/** Who is in a conversation, and the number that tells that nobody is in between. */
export function MembersPage(props: { params: JsonObject }) {
  const id = String(props.params.conversation)
  const [safety, setSafety] = createSignal<{
    name: string
    number: string
    verified: boolean
    key_changed: boolean
  } | null>(null)
  const here = createMemo(() => people().filter((p) => conversation(id)?.people.some((q) => q.name === p.name)))
  const look = (p: Person) =>
    act(async () => {
      const got = await call<{ number: string; verified: boolean; key_changed: boolean }>('person::safety', {
        person: p.name,
      })
      setSafety({ name: p.name, ...got })
    })
  const verify = (person: string, verified: boolean) =>
    act(async () => {
      await call('person::verify', { person, verified })
      setSafety((s) => (s ? { ...s, verified } : s))
    })
  const accept = async (person: Person) => {
    const yes = await iii.ui.confirm({
      title: `Accept ${person.display_name}'s new key?`,
      message: `Do it only after ${person.display_name} told you, in person or on a call, that they started over. Otherwise somebody else may be reading.`,
      confirm: 'Accept new key',
    })
    if (yes)
      await act(
        async () => (await call('person::trust', { person: person.name }), await readLists(), await look(person)),
      )
  }
  return (
    <Page testTag="members" title="People">
      <Scroll weight={1}>
        <Column gap={12} padding={[16, 20]}>
          <For each={here()}>
            {(p) => (
              <Column gap={8}>
                <Button
                  testTag={`member-${p.name}`}
                  kind="ghost"
                  icon={p.key_changed ? 'triangle-alert' : p.verified ? 'shield-check' : 'user'}
                  enabled={!p.me && p.in_chat}
                  onPress={() => void look(p)}
                >
                  {`${p.display_name}${p.me ? ' (you)' : p.active ? '' : ' (left the team)'}${p.key_changed ? ': security key changed' : ''}`}
                </Button>
                <Show when={safety()?.name === p.name}>
                  <Column gap={8} padding={[0, 12]}>
                    <Text role="small" tone="secondary">
                      Compare this number with {p.display_name} in person or on a call. When both of you see the same,
                      nobody is in between.
                    </Text>
                    <Text testTag="safety" role="code" selectable>
                      {safety()?.number}
                    </Text>
                    <Show
                      when={!p.key_changed}
                      fallback={
                        <Button testTag="accept-key" onPress={() => void accept(p)}>
                          Accept new key
                        </Button>
                      }
                    >
                      <Checkbox
                        testTag="verified"
                        checked={!!safety()?.verified}
                        onChange={(on) => void verify(p.name, on)}
                      >
                        We compared it, and it is the same
                      </Checkbox>
                    </Show>
                  </Column>
                </Show>
              </Column>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}
