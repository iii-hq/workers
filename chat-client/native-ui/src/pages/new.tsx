import {
  Avatar,
  Button,
  Card,
  Checkbox,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Sheet,
  Show,
  StatusPanel,
  Switch,
  Text,
  TextField,
  type Tone,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation, Person } from '../api'
import { act, call } from '../api'
import { LEAD, Section } from '../parts'
import { conversation, invitePeople, openWith, outside, people, readLists, setOpen } from '../state'

const why = (p: Person) => (!p.in_chat ? 'Has not opened the chat yet' : p.key_changed ? 'Security key changed' : null)

/** Everybody one can write to, as rows: a tap chooses, another takes it back. */
function PeoplePicker(props: { chosen: string[]; onChange: (names: string[]) => void }) {
  const others = createMemo(() => people().filter((p) => p.active && !p.me))
  const toggle = (name: string) =>
    props.onChange(
      props.chosen.includes(name) ? props.chosen.filter((other) => other !== name) : [...props.chosen, name],
    )
  return (
    <Show
      when={others().length > 0}
      fallback={
        <EmptyState
          icon="users"
          title="Nobody else is here yet"
          description="Whoever your team's computer lets in finds the team in Team chat, and taps Join."
          actions={
            <Button testTag="invite" icon="user-plus" onPress={() => void invitePeople()}>
              Invite people
            </Button>
          }
        />
      }
    >
      <Column>
        <For each={others()}>
          {(p) => (
            <ListRow
              testTag={`person-${p.name}`}
              title={p.display_name}
              subtitle={why(p)}
              enabled={!why(p)}
              selected={props.chosen.includes(p.name)}
              onPress={() => toggle(p.name)}
              leading={<Avatar name={p.display_name} size={LEAD} />}
              trailing={<Icon visible={props.chosen.includes(p.name)} name="check" size={18} />}
            />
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
    <Page
      testTag="direct"
      title="New direct message"
      bottom={
        <Row padding={[8, 12]}>
          <Button
            testTag="begin"
            kind="primary"
            loading={busy()}
            enabled={!busy() && chosen().length > 0}
            onPress={() => void begin()}
          >
            Start
          </Button>
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column>
          <Text role="small" tone="muted" padding={[12, 16, 8, 16]}>
            One person, or a few. Only the people in it can read it.
          </Text>
          <PeoplePicker chosen={chosen()} onChange={setChosen} />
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
    <Page
      testTag="channel"
      title="New channel"
      bottom={
        <Row padding={[8, 12]}>
          <Button
            testTag="create"
            kind="primary"
            loading={busy()}
            enabled={!busy() && name().trim() !== ''}
            onPress={() => void create()}
          >
            Create channel
          </Button>
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column>
          <Column gap={16} padding={[16, 16, 4, 16]}>
            <TextField
              testTag="name"
              label="Name"
              leadingIcon="hash"
              placeholder="releases"
              autocorrect={false}
              value={name()}
              onChange={setName}
            />
            <TextField testTag="topic" label="What it is for (optional)" value={topic()} onChange={setTopic} />
            <Column gap={4}>
              <Switch testTag="private" checked={secret()} onChange={setSecret} a11yLabel="Private" label="Private" />
              <Text role="small" tone="muted">
                {secret()
                  ? 'Only the people you add can see it, and it is encrypted. This cannot be changed later.'
                  : 'Everyone on the team can find it and join.'}
              </Text>
            </Column>
          </Column>
          <Section>People</Section>
          <PeoplePicker chosen={chosen()} onChange={setChosen} />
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
      await act(async () => {
        await call('person::trust', { person: person.name })
        await readLists()
        await look(person)
      })
  }
  /** The person whose number is on screen. */
  const asked = () => people().find((p) => p.name === safety()?.name)
  const says = (p: Person): [string | null, Tone] => {
    if (p.key_changed) return ['Security key changed', 'warning']
    if (!p.active) return ['Left the team', 'faint']
    if (p.me) return [null, 'faint']
    if (!p.in_chat) return ['Has not opened the chat yet', 'faint']
    return p.verified ? ['Number compared', 'success'] : [null, 'faint']
  }
  return (
    <Page testTag="members" title="People">
      <Scroll weight={1}>
        <Column padding={[8, 0]}>
          <For each={here()}>
            {(p) => (
              <ListRow
                testTag={`member-${p.name}`}
                title={p.me ? `${p.display_name} (you)` : p.display_name}
                subtitle={says(p)[0]}
                subtitleTone={says(p)[1]}
                chevron={!p.me && p.in_chat && !outside()}
                onPress={() => {
                  if (!p.me && p.in_chat && !outside()) void look(p)
                }}
                leading={<Avatar name={p.display_name} size={LEAD} />}
              />
            )}
          </For>
        </Column>
      </Scroll>
      <Sheet
        testTag="safety-sheet"
        open={safety() !== null}
        title={asked()?.display_name ?? ''}
        onDismiss={() => setSafety(null)}
      >
        <Show when={asked()} keyed={false}>
          {(p) => (
            <Column gap={14} padding={[0, 0, 16, 0]}>
              <Show when={p().key_changed}>
                <StatusPanel
                  variant="warn"
                  icon="triangle-alert"
                  headline="Security key changed"
                  detail={`${p().display_name} started over, or somebody else is writing under this name.`}
                />
              </Show>
              <Text role="small" tone="secondary">
                Compare this number with {p().display_name} in person or on a call. When both of you see the same,
                nobody is in between.
              </Text>
              <Card>
                <Text testTag="safety" role="code" selectable>
                  {safety()?.number}
                </Text>
              </Card>
              <Show
                when={!p().key_changed}
                fallback={
                  <Button testTag="accept-key" kind="primary" onPress={() => void accept(p())}>
                    Accept new key
                  </Button>
                }
              >
                <Checkbox
                  testTag="verified"
                  checked={!!safety()?.verified}
                  onChange={(on) => void verify(p().name, on)}
                >
                  We compared it, and it is the same
                </Checkbox>
              </Show>
            </Column>
          )}
        </Show>
      </Sheet>
    </Page>
  )
}
