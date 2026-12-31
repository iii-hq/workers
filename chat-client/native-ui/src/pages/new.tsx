import {
  Avatar,
  Button,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Switch,
  Text,
  TextField,
  type Tone,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation, Person } from '../api'
import { act, call } from '../api'
import { dot } from '../own'
import { LEAD, Section } from '../parts'
import { conversation, invitePeople, online, openWith, outside, people, readLists, setOpen } from '../state'

const why = (p: Person) => (!p.in_chat ? 'Has not opened the chat yet' : p.key_changed ? 'Security key changed' : null)

/** Everybody one can write to, but for those who are `out`, as rows: a tap chooses, another takes it back. */
function PeoplePicker(props: { chosen: string[]; out?: string[]; onChange: (names: string[]) => void }) {
  const others = createMemo(() => people().filter((p) => p.active && !p.me && !props.out?.includes(p.name)))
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
          title={props.out ? 'Everybody is in it already' : 'Nobody else is here yet'}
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
    if (busy()) return
    setBusy(true)
    // Once it worked the page goes: nothing is pressed in it any more.
    if (await openWith(chosen())) page.pop()
    else setBusy(false)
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
    if (busy()) return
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
    if (made) page.pop()
    else setBusy(false)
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

export function AddPeoplePage(props: { params: JsonObject }) {
  const page = usePage()
  const c = () => conversation(String(props.params.conversation))
  const [chosen, setChosen] = createSignal<string[]>([])
  const [busy, setBusy] = createSignal(false)
  const add = async () => {
    const to = c()
    if (busy() || !to) return
    setBusy(true)
    const added = await act(async () => {
      await call('conversation::add', { conversation: to.id, people: chosen() })
      await readLists()
    })
    if (added) page.pop()
    else setBusy(false)
  }
  return (
    <Page
      testTag="add-people"
      title={`Add people to #${c()?.title ?? ''}`}
      bottom={
        <Row padding={[8, 12]}>
          <Button
            testTag="add"
            kind="primary"
            loading={busy()}
            enabled={!busy() && !!c() && chosen().length > 0}
            onPress={() => void add()}
          >
            Add
          </Button>
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column>
          <Text role="small" tone="muted" padding={[12, 16, 8, 16]}>
            {c()?.kind === 'private'
              ? 'They will read what was said here before, too.'
              : 'They are told of new messages from now on.'}
          </Text>
          <PeoplePicker chosen={chosen()} out={c()?.people.map((p) => p.name) ?? []} onChange={setChosen} />
        </Column>
      </Scroll>
    </Page>
  )
}

/** Who is in a conversation. */
export function Members(props: { conversation: string }) {
  const here = createMemo(() =>
    people().filter((p) => conversation(props.conversation)?.people.some((q) => q.name === p.name)),
  )
  /** As for the other changes of a channel: who is in it, with the server at hand. */
  const mayChange = () => {
    const c = conversation(props.conversation)
    return !!c && c.kind !== 'direct' && c.member && !c.archived && online() && !outside()
  }
  const takeOut = async (p: Person) => {
    const c = conversation(props.conversation)
    if (!c) return
    const yes = await iii.ui.confirm({
      title: `Remove ${p.display_name} from #${c.title}?`,
      message:
        c.kind === 'private'
          ? 'They cannot read it any more. What they read here goes from their machines, too.'
          : 'They can still read it, and join again.',
      confirm: 'Remove',
      destructive: true,
    })
    if (!yes) return
    await act(async () => {
      await call('conversation::remove', { conversation: c.id, person: p.name })
      await readLists()
    }, `remove ${c.id} ${p.name}`)
  }
  const says = (p: Person): [string | null, Tone] => {
    if (p.key_changed) return ['Security key changed', 'warning']
    if (!p.active) return ['Left the team', 'faint']
    if (p.me) return [p.title, 'faint']
    if (!p.in_chat) return ['Has not opened the chat yet', 'faint']
    return p.verified ? ['Number compared', 'success'] : [p.title, 'faint']
  }
  return (
    <>
      <Scroll weight={1}>
        <Column padding={[8, 0]}>
          <Show when={mayChange()}>
            <Row padding={[4, 16, 8, 16]} align="center">
              <Text
                role="small"
                tone="muted"
                weight={1}
                text={here().length === 1 ? '1 person' : `${here().length} people`}
              />
              <Button
                testTag="add-to"
                small
                icon="user-plus"
                onPress={() => void iii.nav.push('add-people', { conversation: props.conversation })}
              >
                Add
              </Button>
            </Row>
          </Show>
          <For each={here()}>
            {(p) => (
              <ListRow
                testTag={`member-${p.name}`}
                title={p.me ? `${p.display_name} (you)` : p.display_name}
                subtitle={says(p)[0]}
                subtitleTone={says(p)[1]}
                chevron
                onPress={() => void iii.nav.push('person', { person: p.name })}
                leading={<Avatar name={p.display_name} status={dot(p)} size={LEAD} />}
                trailing={
                  <IconButton
                    testTag={`remove-${p.name}`}
                    icon="x"
                    label={`Remove ${p.display_name} from this channel`}
                    size={28}
                    tone="faint"
                    visible={mayChange() && !p.me && !conversation(props.conversation)?.main}
                    onPress={() => void takeOut(p)}
                  />
                }
              />
            )}
          </For>
        </Column>
      </Scroll>
    </>
  )
}
