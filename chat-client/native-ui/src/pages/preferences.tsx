/** What the person wants to be told of. Every control keeps what it says at once; what could not be kept goes back. */
import {
  Button,
  Chip,
  Column,
  createSignal,
  For,
  Icon,
  iii,
  ListRow,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Switch,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { DAYS, keywordsIn, overNight, quietOf, SERVER_SEES, withDay } from '../../../ui/src/people'
import { act, call, type Level, type Prefs, type Quiet, say } from '../api'
import { known, prefs, readPrefs, setPrefs } from '../own'
import { Loading, NotRead, Section } from '../parts'
import { status } from '../state'
import { asClock, pickClock } from '../when'

const LEVELS: [Level, string][] = [
  ['all', 'All new messages'],
  ['mentions', 'Mentions and direct messages'],
  ['nothing', 'Nothing'],
]

export function PreferencesPage() {
  const [problem, setProblem] = createSignal<string | null>(null)
  const read = async () => {
    setProblem(null)
    await readPrefs().catch((error) => setProblem(say(error)))
  }
  onMount(() => void read())
  return (
    <Page testTag="preferences" title="Preferences">
      <Show
        when={prefs()}
        keyed={false}
        fallback={
          <Show when={problem()} fallback={<Loading />}>
            <NotRead
              testTag="no-preferences"
              title="Your preferences did not come"
              why={problem()}
              onAgain={() => void read()}
            />
          </Show>
        }
      >
        {(now) => <Settings prefs={now()} />}
      </Show>
    </Page>
  )
}

function Settings(props: { prefs: Prefs }) {
  return (
    <Scroll weight={1}>
      <Column padding={[0, 0, 16, 0]}>
        <Section>Notify me about</Section>
        <For each={LEVELS}>
          {([level, title]) => (
            <ListRow
              testTag={`level-${level}`}
              title={title}
              padding={[0, 16]}
              selected={props.prefs.level === level}
              onPress={() => void setPrefs({ level })}
              trailing={<Icon visible={props.prefs.level === level} name="check" size={18} />}
            />
          )}
        </For>
        <Keywords words={props.prefs.keywords} />
        <QuietHours prefs={props.prefs} />
        <Section>Messages</Section>
        <Column padding={[0, 16]} gap={4}>
          <Switch
            testTag="previews"
            label="Previews for links I send"
            checked={props.prefs.previews}
            onChange={(previews) => void setPrefs({ previews })}
          />
          <Text role="small" tone="muted">
            This machine opens the link and sends its title and picture along.
          </Text>
          <Switch
            testTag="sound"
            label="Sound"
            checked={props.prefs.sound}
            onChange={(sound) => void setPrefs({ sound })}
          />
          <Text role="small" tone="muted">
            Notices and their sound come in the browser. The iii app gives none yet.
          </Text>
        </Column>
        <Writers />
        <Text
          testTag="server-sees"
          role="small"
          tone="muted"
          padding={[14, 16, 0, 16]}
          visible={known()}
          text={SERVER_SEES}
        />
      </Column>
    </Scroll>
  )
}

/** Who gets the sound of what the person says, with their yes. */
function Writers() {
  const [all, setAll] = createSignal<readonly { service: string; name: string }[]>([])
  const read = async () =>
    setAll((await call<{ services: { service: string; name: string }[] }>('voice::agreed')).services)
  // Without the list there is nothing to stop.
  if (status()?.can.voice) void read().catch(() => {})
  const stop = (service: string) =>
    act(async () => {
      await call('voice::forget', { service })
      await read()
    }, `stop ${service}`)
  return (
    <Show when={all().length > 0}>
      <Section>Voice messages</Section>
      <For each={all()}>
        {({ service, name }) => (
          <Row gap={10} align="center" padding={[4, 16]}>
            <Text
              testTag={`agreed-${service}`}
              weight={1}
              text={`${name} writes the words of your voice messages down`}
            />
            <Button testTag={`stop-${service}`} small onPress={() => void stop(service)}>
              Stop
            </Button>
          </Row>
        )}
      </For>
    </Show>
  )
}

function Keywords(props: { words: string[] }) {
  const kept = () => props.words.join(', ')
  /** Null while nobody writes in it: it shows what is kept, also what another machine changed. */
  const [text, setText] = createSignal<string | null>(null)
  const save = async () => {
    const written = text()
    if (written === null) return
    const keywords = keywordsIn(written)
    // What could not be kept stays in the field.
    if (keywords.join(', ') === kept() || (await setPrefs({ keywords }))) setText(null)
  }
  onCleanup(() => void save())
  return (
    <Column padding={[12, 16, 0, 16]}>
      <TextField
        testTag="keywords"
        label="Keywords"
        hint="Told as a mention when somebody writes one of them. Put a comma between two."
        placeholder="billing, invoice"
        value={text() ?? kept()}
        onChange={setText}
        onSubmit={() => void save()}
        onFocus={(focused) => {
          if (!focused) void save()
        }}
      />
    </Column>
  )
}

function QuietHours(props: { prefs: Prefs }) {
  const quiet = () => quietOf(props.prefs, iii.env.timeZone)
  const on = () => !!props.prefs.quiet && !props.prefs.quiet.off
  const change = (what: Partial<Quiet>) => void setPrefs({ quiet: { ...quiet(), ...what } })
  const pick = async (which: 'from' | 'to', title: string) => {
    const time = await pickClock(title, quiet()[which])
    if (time) change({ [which]: time })
  }
  return (
    <>
      <Section>Quiet hours</Section>
      <Column padding={[0, 16, 4, 16]}>
        <Switch
          testTag="quiet"
          label="No notices at these times"
          checked={on()}
          onChange={(yes) => change({ off: !yes })}
        />
      </Column>
      <Show when={on()}>
        <Row wrap gap={6} padding={[0, 16, 4, 16]}>
          <For each={DAYS}>
            {(name, i) => (
              <Chip
                testTag={`day-${i() + 1}`}
                a11yLabel={name}
                text={name.slice(0, 2)}
                selected={quiet().days.includes(i() + 1)}
                onPress={() => void setPrefs({ quiet: withDay(quiet(), i() + 1, !quiet().days.includes(i() + 1)) })}
              />
            )}
          </For>
        </Row>
        <ListRow
          testTag="quiet-from"
          title="From"
          padding={[0, 16]}
          chevron
          trailing={<Text tone="muted" text={asClock(quiet().from)} />}
          onPress={() => void pick('from', 'Quiet from')}
        />
        <ListRow
          testTag="quiet-to"
          title={overNight(quiet()) ? 'To, the next day' : 'To'}
          padding={[0, 16]}
          chevron
          trailing={<Text tone="muted" text={asClock(quiet().to)} />}
          onPress={() => void pick('to', 'Quiet until')}
        />
      </Show>
    </>
  )
}
