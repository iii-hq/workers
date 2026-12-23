/** Opening a computer (D17): this one, a fresh sandbox, or another one; and what is missing for it to work. */
import {
  Badge,
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  Icon,
  type IconName,
  iii,
  type JsonObject,
  ListRow,
  onMount,
  Page,
  type PageRef,
  Scroll,
  Show,
  type StepItem,
  Steps,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { READABLE } from '../drive'
import { FN, type Session, why } from '../model/api'
import { isNative, nativeName, readable } from '../model/words'
import { call, change, load, nameOf, session, sessions, setChosen } from '../store'
import { Middle } from '../ui'

type Kind = 'native' | 'sandbox' | 'remote'

/** What is opened, so that Back and forth keeps what was written. */
const [kind, setKind] = createSignal<Kind | null>(null)
const [image, setImage] = createSignal('desktop')
const [address, setAddress] = createSignal('')
const [failure, setFailure] = createSignal<{ kind: Kind; message: string } | null>(null)
const [opening, setOpening] = createSignal<Kind | null>(null)

/** What macOS asks of whoever runs the worker, by the words of its refusal. */
const GRANTS = [
  { is: /screen recording/i, name: 'Screen Recording', without: 'so the picture would show only the wallpaper' },
  { is: /accessibility/i, name: 'Accessibility', without: 'so clicks and typing would be dropped' },
] as const
const missing = (message: string) => GRANTS.findIndex((g) => g.is.test(message))

/** An address the worker can connect to, or what is wrong with it. */
export function addressError(text: string): string | null {
  if (/^wss?:\/\/[^\s/:]+(:\d{1,5})?(\/\S*)?$/i.test(text) || /^[^\s/:]+:\d{1,5}$/.test(text)) return null
  return 'Write the whole address, for instance ws://front-desk.acme.internal:8000'
}

function said(message: string, kind: Kind): string {
  const cap = /session cap reached \((\d+)\)/.exec(message)
  if (cap) {
    return `${cap[1] === '1' ? 'One computer is' : `${cap[1]} computers are`} open, the most this worker allows. Stop one, or raise max_sessions in its configuration.`
  }
  return kind === 'sandbox' ? `The sandbox didn’t start. ${message}` : message
}

/** The system of the engine's computer, which names it before it is open. */
const [os, setOs] = createSignal('')
async function readOs(): Promise<void> {
  if (os()) return
  try {
    const { os } = (await call(FN.displays)) as { os?: unknown }
    if (typeof os === 'string') setOs(os)
  } catch {
    // It stays "This computer".
  }
}

function Form(props: { onOpen: (session: string) => void }) {
  onMount(() => void readOs())
  const native = createMemo((): Session | undefined => sessions()?.find(isNative))
  // The one people come for; a sandbox once it is open.
  const picked = (): Kind => kind() ?? (native() ? 'sandbox' : 'native')
  const here = () => (native() ? nameOf(native()) : nativeName(os()))
  const [touched, setTouched] = createSignal(false)
  const wrong = () =>
    picked() === 'sandbox'
      ? image().trim()
        ? null
        : 'Write the name of an image, for instance desktop'
      : picked() === 'remote'
        ? addressError(address().trim())
        : null
  const failed = () => {
    const f = failure()
    return f?.kind === picked() ? f.message : null
  }
  const grant = () => (picked() === 'native' && failed() ? missing(failed() ?? '') : -1)

  const open = async () => {
    setTouched(true)
    if (wrong() || opening()) return
    const what = picked()
    setFailure(null)
    setOpening(what)
    try {
      const payload: JsonObject =
        what === 'native'
          ? { native: true }
          : what === 'sandbox'
            ? { image: image().trim() }
            : { endpoint: address().trim() }
      // A sandbox's first start fetches its image: it takes the longest there is.
      const { session_id } = (await change(FN.start, payload, 120_000)) as { session_id?: unknown }
      if (typeof session_id !== 'string') throw new Error('It didn’t say which computer it opened.')
      // Its first picture: a screen that can't be seen says so here, not on the wall.
      try {
        await call(FN.look, { session_id }, 30_000)
      } catch (e) {
        if (what === 'native' && missing(why(e)) >= 0) {
          await change(FN.stop, { session_id }).catch(() => undefined)
          throw e
        }
      }
      setChosen(session_id)
      await load()
      setTouched(false)
      setKind(null)
      props.onOpen(session_id)
    } catch (e) {
      setFailure({ kind: what, message: why(e) })
    } finally {
      setOpening(null)
    }
  }

  const steps = (): StepItem[] => {
    const g = grant()
    const wait = opening() === picked()
    if (picked() === 'native') {
      return [
        { title: 'The engine runs on it', state: 'done' },
        {
          title: 'Its screen can be seen',
          state: wait ? 'active' : g === 0 ? 'failed' : g > 0 ? 'done' : 'pending',
          ...(g === 0 ? { detail: grantText(0) } : {}),
        },
        {
          title: 'It can be clicked and typed on',
          state: g === 1 ? 'failed' : 'pending',
          ...(g === 1 ? { detail: grantText(1) } : {}),
        },
        { title: 'The first picture arrives', state: 'pending' },
      ]
    }
    return [
      {
        title: picked() === 'sandbox' ? 'A fresh desktop starts' : 'The computer answers',
        state: 'active',
        ...(picked() === 'sandbox'
          ? { detail: 'The first time it fetches the image, which can take a few minutes.' }
          : {}),
      },
      { title: 'The first picture arrives', state: 'pending' },
    ]
  }
  const label = () => {
    if (grant() >= 0) return 'I turned it on, check again'
    if (failed()) return 'Try again'
    return { native: `Open ${here().replace(/^This c/, 'this c')}`, sandbox: 'Open a sandbox', remote: 'Connect' }[
      picked()
    ]
  }

  return (
    <Middle>
      <Scroll weight={1}>
        <Column gap={16} padding={[8, 0, 24, 0]}>
          <Column>
            <Choice
              kind="native"
              icon="laptop"
              title={here()}
              detail="The one the engine runs on"
              on={picked() === 'native'}
              open={!!native()}
            />
            <Divider />
            <Choice
              kind="sandbox"
              icon="box"
              title="A sandbox"
              detail="A fresh desktop, gone when you stop it"
              on={picked() === 'sandbox'}
            />
            <Divider />
            <Choice
              kind="remote"
              icon="globe"
              title="Another computer"
              detail="Any that runs a computer server"
              on={picked() === 'remote'}
            />
            <Divider />
          </Column>
          <Column padding={[0, 16]} gap={16}>
            <Show when={picked() === 'sandbox'}>
              <TextField
                testTag="image"
                label="Image"
                value={image()}
                hint="The desktop the sandbox starts from."
                error={touched() ? wrong() : null}
                autocorrect={false}
                enabled={!opening()}
                onChange={setImage}
                onSubmit={() => void open()}
              />
            </Show>
            <Show when={picked() === 'remote'}>
              <TextField
                testTag="address"
                label="Address"
                value={address()}
                placeholder="ws://"
                hint="Only connect to a computer you trust: whoever answers there gets what is typed on it."
                error={touched() ? wrong() : null}
                keyboard="url"
                imeAction="go"
                enabled={!opening()}
                onChange={setAddress}
                onSubmit={() => void open()}
              />
              <Text
                role="small"
                tone="attention"
                testTag="readable"
                visible={!addressError(address().trim()) && readable(address())}
              >
                {READABLE}
              </Text>
            </Show>
            <Show when={opening() || grant() >= 0}>
              <Steps testTag="steps" items={steps()} />
            </Show>
            <Show when={failed() && grant() < 0}>
              <Text tone="danger" selectable testTag="failure">
                {said(failed() ?? '', picked())}
              </Text>
            </Show>
          </Column>
        </Column>
      </Scroll>
      <Column padding={16}>
        <Button
          testTag="open"
          kind="primary"
          width={-1}
          loading={!!opening()}
          enabled={iii.env.online}
          onPress={() => void open()}
        >
          {label()}
        </Button>
      </Column>
    </Middle>
  )
}

const grantText = (i: number) =>
  `${GRANTS[i].name} is off, ${GRANTS[i].without}. On this Mac, open System Settings, Privacy & Security, ${GRANTS[i].name}, and turn on “computer”, or the program that started it, such as Terminal. Then restart it.`

function Choice(props: { kind: Kind; icon: IconName; title: string; detail: string; on: boolean; open?: boolean }) {
  return (
    <ListRow
      testTag={`choose-${props.kind}`}
      icon={props.icon}
      title={props.title}
      subtitle={props.detail}
      selected={props.on}
      enabled={!props.open && !opening()}
      onPress={() => {
        setKind(props.kind)
        setFailure(null)
      }}
      trailing={
        <Show when={props.open} fallback={<Icon name="check" visible={props.on} />}>
          <Badge variant="ok">Open</Badge>
        </Show>
      }
    />
  )
}

/** On the wall while none is open: the same form in its place. */
export const First = () => <Form onOpen={() => undefined} />

export function AddPage() {
  const page: PageRef = usePage()
  const count = () => sessions()?.length ?? 0
  return (
    <Page title="Open a computer" subtitle={count() ? `${count()} open` : 'None is open yet'}>
      <Form
        onOpen={(id) => {
          if (session(id)) iii.nav.replace(page, 'live', { session: id })
          else iii.nav.pop(page)
        }}
      />
    </Page>
  )
}
