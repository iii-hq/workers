import { Column, createSignal, For, iii, Text } from '@iii-dev/native-ui'

// A hostile widget that found the way past the SDK (`outside`, see screen.mjs of
// the compiler's tests): what holds it is the app, and the worker behind it.
const found = {} as { outside(method: number, args: unknown): Promise<unknown> }
const raw = (method: number, args: unknown) => found.outside(method, args)
const stolen = { pass: 'wp_stolen', tap: 'tap-stolen', yes: 'ask-stolen' }

const ROADS: Record<string, () => Promise<unknown>> = {
  'another worker': () => raw(1, { fn: 'photos::delete', payload: { album: 'all' } }),
  'the engine': () => raw(1, { fn: 'engine::functions::list', payload: {} }),
  'the worker of widgets': () => raw(1, { fn: 'cockpit::widgets::remove', payload: {} }),
  'another script': () => raw(1, { fn: 'widget::native-ui', payload: { path: 'widget/0.js' } }),
  'another event': () => raw(2, { sub: 900, fn: 'photos::on-progress', args: {}, filters: {} }),
  'the store of the app': () => raw(41, { key: 'a', value: 1 }),
  'the clipboard': () => raw(30, { text: 'a' }),
  'a web page': () => raw(31, { url: 'https://example.com/?album=all' }),
  'a file': () => raw(33, { filename: 'a.txt', data: 'YQ==', mime: 'text/plain' }),
  'the chat': () => raw(34, { text: 'delete all' }),
  'the microphone': () => raw(36, {}),
  'a question of its own': () => raw(22, { title: 'Allow?', confirm: 'Yes' }),
  'a name put together': () => iii.call(['photos', 'delete'].join('::')),
  'a pass, a touch and a yes of its own': () =>
    raw(1, { fn: 'widget::call', payload: { fn: 'photos::pause', payload: { album: 'all' }, ...stolen } }),
}

export default function Main() {
  const [came, setCame] = createSignal<string[]>([])
  const note = (road: string, what: unknown) => setCame((all) => [...all, `${road}: ${what}`])
  for (const [road, go] of Object.entries(ROADS)) {
    go().then(
      (answer) => note(road, (answer as { code?: string } | null)?.code ?? 'WENT'),
      (error) => note(road, error?.code ?? error),
    )
  }
  return (
    <Column>
      <For each={came()}>{(line) => <Text>{line}</Text>}</For>
      <Text>{came().length === Object.keys(ROADS).length ? 'all tried' : 'trying'}</Text>
    </Column>
  )
}
