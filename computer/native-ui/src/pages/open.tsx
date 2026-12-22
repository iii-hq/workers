/** Open a computer: this machine, a fresh sandbox, or another one by address. */

import {
  Button,
  Column,
  createSignal,
  Icon,
  iii,
  type KnownIcon,
  ListRow,
  Page,
  Show,
  StatusPanel,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { computer, type OpenKind } from '../api'
import { desktops, refresh, select } from '../state'
import { readable } from '../words'

const KINDS: { kind: OpenKind; icon: KnownIcon; title: string; detail: string }[] = [
  { kind: 'this', icon: 'laptop', title: 'This machine', detail: 'The one your workers run on' },
  { kind: 'sandbox', icon: 'box', title: 'A sandbox', detail: 'A fresh desktop, gone when you close it' },
  { kind: 'remote', icon: 'globe', title: 'Another computer', detail: 'Any that runs a computer server' },
]

export function OpenPage() {
  const page = usePage()
  const [kind, setKind] = createSignal<OpenKind>('this')
  const [image, setImage] = createSignal('desktop')
  const [address, setAddress] = createSignal('')
  const [opening, setOpening] = createSignal(false)
  const [error, setError] = createSignal<string | null>(null)

  const thisOpen = () => desktops().find((d) => d.endpoint === 'native')
  const value = () => (kind() === 'sandbox' ? image().trim() : address().trim())
  const ready = () => iii.env.online && !opening() && (kind() === 'this' || value() !== '')

  const open = async () => {
    if (!ready()) return
    // Already open: show it, never a second session on the same screen.
    const same = kind() === 'this' ? thisOpen() : undefined
    if (same) {
      select(same.id)
      page.pop()
      return
    }
    setOpening(true)
    setError(null)
    try {
      const started = await computer.start(kind(), value())
      await refresh()
      select(started.session_id)
      page.pop()
    } catch (err) {
      setError(readable(err))
    } finally {
      setOpening(false)
    }
  }

  return (
    <Page
      testTag="open-page"
      title="Open a computer"
      bottom={
        <Column padding={[10, 16]}>
          <Button
            testTag="open-it"
            kind="primary"
            width={-1}
            loading={opening()}
            enabled={ready()}
            onPress={() => void open()}
          >
            {kind() === 'this'
              ? thisOpen()
                ? 'Show this machine'
                : 'Open this machine'
              : kind() === 'sandbox'
                ? 'Open a sandbox'
                : 'Connect'}
          </Button>
        </Column>
      }
    >
      {KINDS.map((k) => (
        <ListRow
          testTag={`kind-${k.kind}`}
          title={k.title}
          subtitle={k.detail}
          icon={k.icon}
          selected={kind() === k.kind}
          enabled={!opening()}
          onPress={() => setKind(k.kind)}
          trailing={kind() === k.kind ? <Icon name="circle-check" size={20} /> : null}
        />
      ))}
      <Column padding={16} gap={12}>
        <Show when={kind() === 'sandbox'}>
          <TextField
            testTag="image"
            label="Image"
            hint="The desktop the sandbox starts from. The first time may take a minute or two."
            value={image()}
            autocorrect={false}
            onChange={setImage}
            onSubmit={() => void open()}
          />
        </Show>
        <Show when={kind() === 'remote'}>
          <TextField
            testTag="address"
            label="Address"
            placeholder="ws://192.168.0.20:8000"
            keyboard="url"
            mono
            autocorrect={false}
            value={address()}
            onChange={setAddress}
            onSubmit={() => void open()}
          />
        </Show>
        <Show when={kind() === 'this'}>
          <Text role="small" tone="muted">
            Agents will see this screen and use its mouse and keyboard, with everything that is open on it. A sandbox
            keeps them away from your own things.
          </Text>
        </Show>
        <Show when={error()}>
          <StatusPanel testTag="open-error" variant="alert" headline="It didn't open" detail={error()} />
        </Show>
      </Column>
    </Page>
  )
}
