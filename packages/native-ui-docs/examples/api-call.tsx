/**
 * `iii.call` runs a function of the app's own namespace and resolves with its
 * output, or rejects with an IiiError (`code`, `message`). `iii.on` observes one.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  IiiError,
  iii,
  onCleanup,
  Page,
  Row,
  Scroll,
  Switch,
  Text,
  TextField,
} from '@iii-dev/native-ui'

function Root() {
  const [text, setText] = createSignal('hello')
  const [output, setOutput] = createSignal('Press a button')
  const [busy, setBusy] = createSignal('')

  const run = async (label: string, work: () => Promise<unknown>) => {
    setBusy(label)
    const t0 = performance.now()
    try {
      const value = await work()
      setOutput(`${label} → ${JSON.stringify(value, null, 2)}\n(${Math.round(performance.now() - t0)} ms)`)
    } catch (err) {
      const e = err as IiiError
      setOutput(`${label} → ${e instanceof IiiError ? `IiiError ${e.code}` : 'Error'}: ${e.message}`)
    } finally {
      setBusy('')
    }
  }

  const [events, setEvents] = createSignal<string[]>([])
  const [watching, setWatching] = createSignal(false)
  let stop: (() => void) | undefined
  const watch = (on: boolean) => {
    setWatching(on)
    stop?.()
    stop = on
      ? iii.on<{ text: string }>('docs::on-message', {}, (event) => setEvents([event.text, ...events()].slice(0, 4)))
      : undefined
  }
  onCleanup(() => stop?.())

  return (
    <Page title="iii.call and iii.on">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <TextField label="Payload text" value={text()} onChange={setText} />
          <Row gap={8} wrap>
            <Button
              kind="primary"
              loading={busy() === 'echo'}
              onPress={() => run('echo', () => iii.call('docs::echo', { text: text() }))}
            >
              docs::echo
            </Button>
            <Button loading={busy() === 'slow'} onPress={() => run('slow', () => iii.call('docs::slow'))}>
              docs::slow
            </Button>
            <Button kind="outline" onPress={() => run('fail', () => iii.call('docs::fail'))}>
              docs::fail
            </Button>
            <Button
              kind="outline"
              loading={busy() === 'timeout'}
              onPress={() => run('timeout', () => iii.call('docs::slow', { ms: 3000 }, { timeoutMs: 1000 }))}
            >
              timeoutMs 1000
            </Button>
            <Button kind="ghost" onPress={() => run('forbidden', () => iii.call('other::fn'))}>
              other::fn
            </Button>
          </Row>
          <Card>
            <Text role="code" selectable>
              {output()}
            </Text>
          </Card>
          <Card gap={8}>
            <Switch label="iii.on('docs::on-message')" checked={watching()} onChange={watch} />
            <For each={events()} fallback={<Text tone="muted">No events yet (one every 4 s)</Text>}>
              {(event) => <Text role="small">{event}</Text>}
            </For>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
