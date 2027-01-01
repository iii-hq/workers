/** Choosing a moment: the usual ones as chips, any other on a page. Which they are, the worker says: a script has no zones. */
import {
  Button,
  Chip,
  Column,
  createEffect,
  createSignal,
  For,
  iii,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Scroll,
  Spinner,
  Text,
  TimePicker,
  usePage,
} from '@iii-dev/native-ui'
import { act, type Choices, call, type Moment, type Purpose } from './api'
import { joined } from './parts'

/** Where a clock says 9:00 AM. The app does not tell how the device writes the time. */
const TWELVE = /^(en|en-(us|ca|au|nz|in|ph)|hi(-in)?|es-(mx|co|us)|ar(-eg|-sa)?|ko(-kr)?)$/i
export const place = () => ({ zone: iii.env.timeZone, hour12: TWELVE.test(iii.env.locale) })

/** `19:00` as a clock here writes it. */
export function asClock(time: string): string {
  const [hour, minute] = time.split(':').map(Number)
  if (!place().hour12) return `${hour}:${String(minute).padStart(2, '0')}`
  return `${hour % 12 || 12}:${String(minute).padStart(2, '0')} ${hour < 12 ? 'AM' : 'PM'}`
}

type Read = Moment & { passed: boolean }

export interface Ask {
  title: string
  /** What it is about, such as the first words of the message. */
  subject?: string
  button: string
  /** The line under the wheels, with `{when}` in it: "Goes out {when}." */
  says: string
  note?: string
  purpose: Purpose
  /** The moment that is changed. Without one it begins at tomorrow, 9:00. */
  from?: string
}

/** The page to pick any moment. Null when the person went back. */
export const pickTime = async (ask: Ask): Promise<Moment | null> =>
  (await iii.nav.push('when', { ...ask } as JsonObject)) as Moment | null

/** A time of the day, such as `19:00`. Null when the person went back. */
export const pickClock = async (title: string, from: string): Promise<string | null> =>
  (await iii.nav.push('when', { title, from, kind: 'time' })) as string | null

/** Which moments are the usual ones. Null until the worker said so. */
export function usualMoments(purpose: () => Purpose) {
  const [found, setFound] = createSignal<Choices | null>(null)
  createEffect(() => {
    const asked = purpose()
    void act(async () => setFound(await call<Choices>('when::choices', { purpose: asked, ...place() }, 10_000)))
  })
  return found
}

/** The usual moments. A press on one is the whole choice; the last one opens the page. */
export function WhenChips(props: {
  purpose: Purpose
  /** Null: never, as in "Don't clear". */
  onChoose: (moment: Moment | null) => void
  onPick: () => void
}) {
  const found = usualMoments(() => props.purpose)
  return (
    <Row wrap gap={8} padding={[4, 0, 16, 0]}>
      <For each={found()?.choices ?? []}>
        {(c) => <Chip testTag={`when ${c.label}`} text={c.label} onPress={() => props.onChoose(c.moment)} />}
      </For>
      <Chip testTag="when-pick" text="Pick a time…" onPress={() => props.onPick()} />
    </Row>
  )
}

export const WhenPage = (props: { params: JsonObject }) =>
  props.params.kind === 'time' ? <ClockPage params={props.params} /> : <MomentPage params={props.params} />

function ClockPage(props: { params: JsonObject }) {
  const page = usePage()
  const [time, setTime] = createSignal(String(props.params.from))
  return (
    <Page
      testTag="when"
      title={String(props.params.title)}
      bottom={
        <Row padding={[8, 12]}>
          <Button testTag="when-choose" kind="primary" onPress={() => page.pop(time())}>
            Save
          </Button>
        </Row>
      }
    >
      <Column padding={[12, 16]} align="center">
        <TimePicker testTag="when-picker" kind="time" step={5} value={time()} onChange={setTime} />
      </Column>
    </Page>
  )
}

function MomentPage(props: { params: JsonObject }) {
  const ask = props.params as unknown as Ask
  const page = usePage()
  const [found, setFound] = createSignal<Choices | null>(null)
  const [local, setLocal] = createSignal(ask.from ?? '')
  const [read, setRead] = createSignal<Read | null>(null)
  let here = true
  onCleanup(() => {
    here = false
  })
  void act(async () => {
    const choices = await call<Choices>('when::choices', { purpose: ask.purpose, ...place() }, 10_000)
    if (!here) return
    setFound(choices)
    if (!local()) setLocal(choices.start.local)
  })
  createEffect(() => {
    const asked = local()
    if (!asked) return
    void act(async () => {
      const moment = await call<Read>('when::read', { local: asked, ...place() }, 10_000)
      if (here && asked === local()) setRead(moment)
    })
  })
  const words = () => {
    const now = read()
    if (!now) return ''
    if (now.passed) return 'That time has passed.'
    return joined(' ', ask.says.replace('{when}', now.words), ask.note)
  }
  const choose = async () => {
    const asked = read()
    if (!asked) return
    // It may have gone by while the page stood there.
    await act(async () => {
      const now = await call<Read>('when::read', { local: asked.local, ...place() }, 10_000)
      if (now.passed) setRead(now)
      else page.pop({ at: now.at, local: now.local, words: now.words })
    })
  }
  return (
    <Page
      testTag="when"
      title={ask.title}
      subtitle={ask.subject}
      bottom={
        <Row padding={[8, 12]}>
          <Button testTag="when-choose" kind="primary" enabled={!!read() && !read()?.passed} onPress={choose}>
            {ask.button}
          </Button>
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column gap={12} padding={[12, 16]} align="center">
          <Spinner visible={!local()} padding={32} />
          <TimePicker
            testTag="when-picker"
            visible={!!local()}
            kind="datetime"
            step={5}
            value={local() || null}
            min={found()?.soonest.local ?? null}
            onChange={(value) => {
              setRead(null)
              setLocal(value)
            }}
          />
          <Text testTag="when-words" role="small" tone="muted" alignSelf="start" text={words()} />
        </Column>
      </Scroll>
    </Page>
  )
}
