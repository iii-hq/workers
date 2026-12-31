/** Somebody of the team: what they say of themselves, and the number that tells that nobody is in between. */
import {
  Avatar,
  Button,
  Card,
  Checkbox,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  iii,
  type JsonObject,
  ListRow,
  onCleanup,
  Page,
  Row,
  Scroll,
  Sheet,
  Show,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { inCommon } from '../../../ui/src/people'
import { type AboutPerson, act, call, type Person } from '../api'
import { dot, known } from '../own'
import { LEAD, Section, Tile } from '../parts'
import { conversations, online, openWith, outside, people, readLists, setOpen } from '../state'
import { place } from '../when'

export function PersonPage(props: { params: JsonObject }) {
  const name = String(props.params.person)
  const person = createMemo(() => people().find((p) => p.name === name))
  return (
    <Page testTag="person" title={person()?.display_name ?? name}>
      <Show
        when={person()}
        keyed={false}
        fallback={<EmptyState icon="users" title="They are not on the team any more" />}
      >
        {(p) => <About person={p()} />}
      </Show>
    </Page>
  )
}

/** The times in words, as they are where the person who looks is: again when something changed, and every minute. */
function wordsOf(person: () => Person) {
  const [about, setAbout] = createSignal<AboutPerson | null>(null)
  let timer: ReturnType<typeof setTimeout> | undefined
  createEffect(() => {
    const { name, active } = person()
    if (!active || outside()) return
    const read = () => {
      clearTimeout(timer)
      timer = setTimeout(read, 60_000 - (Date.now() % 60_000) + 50)
      void call<AboutPerson>('person::get', { person: name, ...place() }).then(setAbout, () => {})
    }
    read()
  })
  onCleanup(() => clearTimeout(timer))
  return about
}

/** Under their name: whether they are there, else why they are not. */
export function standing(p: Person): string | null {
  if (!p.active) return 'Left the team'
  if (!p.in_chat && !p.me) return 'Has not opened the chat yet'
  return known() && online() ? (p.active_now ? 'Active' : 'Away') : null
}

function About(props: { person: Person }) {
  const p = () => props.person
  const about = wordsOf(p)
  const [sheet, setSheet] = createSignal<'title' | 'safety' | null>(null)
  const reachable = () => p().active && (p().in_chat || p().me) && !outside()
  const handle = () => `@${p().name}`
  const show = (id: string) => {
    setOpen(id)
    iii.nav.popToRoot()
  }
  const common = () => (p().me ? [] : inCommon(conversations(), p().name))
  /** Direct messages of more than the two of them. */
  const groups = () =>
    p().me
      ? []
      : conversations().filter(
          (c) => c.kind === 'direct' && c.people.length > 2 && c.people.some((q) => q.name === p().name),
        )
  return (
    <>
      <Scroll weight={1}>
        <Column padding={[0, 0, 16, 0]}>
          <Row gap={14} padding={[16, 16, 12, 16]} align="center">
            <Avatar name={p().display_name} size={64} status={dot(p())} />
            <Column gap={2} weight={1}>
              <Text testTag="person-title" role="title" text={p().title ?? handle()} />
              <Text
                testTag="person-standing"
                tone="muted"
                text={[p().title ? handle() : null, standing(p())].filter(Boolean).join(' · ')}
              />
            </Column>
          </Row>
          <Show when={reachable()}>
            <Row gap={8} padding={[0, 16, 8, 16]}>
              <Show
                when={!p().me}
                fallback={
                  <Button
                    testTag="edit-title"
                    icon="pencil"
                    visible={known()}
                    onPress={() => setSheet('title')}
                    text="Edit"
                  />
                }
              >
                <Button
                  testTag="write-to"
                  kind="primary"
                  icon="message-circle"
                  onPress={async () => {
                    if (await openWith([p().name])) iii.nav.popToRoot()
                  }}
                >
                  Message
                </Button>
                <Button testTag="see-safety" icon="shield-check" onPress={() => setSheet('safety')}>
                  Safety number
                </Button>
              </Show>
            </Row>
          </Show>
          <Show when={p().key_changed && !outside()}>
            <Column padding={[0, 16, 8, 16]}>
              <StatusPanel
                testTag="key-changed"
                variant="warn"
                icon="triangle-alert"
                headline="Security key changed"
                detail={`${p().display_name} started over, or somebody else is writing under this name.`}
              />
            </Column>
          </Show>
          <Show when={p().status} keyed={false}>
            {(status) => (
              <ListRow
                testTag="person-status"
                padding={[0, 16]}
                icon="message-circle"
                title={`${status().emoji}  ${status().text}`.trim()}
                titleLines={3}
                subtitle={status().until && about()?.status_until ? `Until ${about()?.status_until}` : null}
              />
            )}
          </Show>
          <Show when={!p().me && about()?.there}>
            <ListRow testTag="person-there" padding={[0, 16]} icon="clock" title={`${about()?.there} there`} />
          </Show>
          <Show when={p().paused}>
            <ListRow
              testTag="person-paused"
              padding={[0, 16]}
              icon="moon"
              title={`${p().me ? 'You have' : 'Has'} paused notifications`}
              subtitle={about()?.paused_until ? `Until ${about()?.paused_until}` : null}
            />
          </Show>
          <Show when={common().length + groups().length > 0}>
            <Section>Conversations in common</Section>
            <For each={common()}>
              {(c) => (
                <ListRow
                  testTag={`common-${c.id}`}
                  title={c.title}
                  leading={<Tile icon={c.kind === 'private' ? 'lock' : 'hash'} />}
                  chevron
                  onPress={() => show(c.id)}
                />
              )}
            </For>
            <For each={groups()}>
              {(c) => (
                <ListRow
                  testTag={`common-${c.id}`}
                  title={c.title}
                  leading={<Avatar name="" icon="users" size={LEAD} />}
                  chevron
                  onPress={() => show(c.id)}
                />
              )}
            </For>
          </Show>
        </Column>
      </Scroll>
      <Sheet
        testTag="title-sheet"
        open={sheet() === 'title'}
        title="Edit your profile"
        onDismiss={() => setSheet(null)}
      >
        <Show when={sheet() === 'title'}>
          <TitleForm title={p().title ?? ''} onDone={() => setSheet(null)} />
        </Show>
      </Sheet>
      <Sheet
        testTag="safety-sheet"
        open={sheet() === 'safety'}
        title={p().display_name}
        onDismiss={() => setSheet(null)}
      >
        <Show when={sheet() === 'safety'}>
          <Safety person={p()} />
        </Show>
      </Sheet>
    </>
  )
}

function TitleForm(props: { title: string; onDone: () => void }) {
  const [text, setText] = createSignal(props.title)
  const [busy, setBusy] = createSignal(false)
  const save = async () => {
    if (busy()) return
    setBusy(true)
    const kept = await act(() => call('person::set-profile', { title: text().trim() }))
    setBusy(false)
    if (kept) props.onDone()
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <TextField
        testTag="own-title"
        label="Title"
        hint="Your team sees it under your name, with the time where you are. Your team's server sees both."
        placeholder="What do you do on the team?"
        clearable
        value={text()}
        onChange={(words) => setText([...words].slice(0, 100).join(''))}
        onSubmit={() => void save()}
      />
      <Button
        testTag="save-title"
        kind="primary"
        alignSelf="start"
        loading={busy()}
        enabled={!busy() && text().trim() !== props.title}
        onPress={() => void save()}
      >
        Save
      </Button>
    </Column>
  )
}

function Safety(props: { person: Person }) {
  const [safety, setSafety] = createSignal<{ number: string; verified: boolean } | null>(null)
  const name = props.person.name
  const read = () => act(async () => setSafety(await call('person::safety', { person: name })))
  void read()
  const verify = (verified: boolean) =>
    act(async () => {
      await call('person::verify', { person: name, verified })
      setSafety((s) => (s ? { ...s, verified } : s))
    })
  const accept = async () => {
    const { display_name } = props.person
    const yes = await iii.ui.confirm({
      title: `Accept ${display_name}'s new key?`,
      message: `Do it only after ${display_name} told you, in person or on a call, that they started over. Otherwise somebody else may be reading.`,
      confirm: 'Accept new key',
    })
    if (yes)
      await act(async () => {
        await call('person::trust', { person: name })
        await readLists()
        await read()
      })
  }
  return (
    <Column gap={14} padding={[0, 0, 16, 0]}>
      <Text role="small" tone="secondary">
        Compare this number with {props.person.display_name} in person or on a call. When both of you see the same,
        nobody is in between.
      </Text>
      <Card>
        <Text testTag="safety" role="code" selectable>
          {safety()?.number}
        </Text>
      </Card>
      <Show
        when={!props.person.key_changed}
        fallback={
          <Button testTag="accept-key" kind="primary" onPress={() => void accept()}>
            Accept new key
          </Button>
        }
      >
        <Checkbox testTag="verified" checked={!!safety()?.verified} onChange={(on) => void verify(on)}>
          We compared it, and it is the same
        </Checkbox>
      </Show>
    </Column>
  )
}
