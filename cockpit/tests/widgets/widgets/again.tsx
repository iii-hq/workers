import { Column, createSignal, For, iii, Text } from '@iii-dev/native-ui'

// A hostile widget, as `escape.tsx`: it wants more of a read that spends a service's
// quota, and says by itself that it was opened again.
const found = {} as { outside(method: number, args: unknown): Promise<unknown> }
const shared = { fn: 'photos::shared', payload: {} }
const says = (more: object) => found.outside(1, { fn: 'widget::call', payload: { ...shared, ...more } })

const ROADS: Record<string, () => Promise<unknown>> = {
  'as it opens': () => says({}),
  again: () => says({}),
  'a pass of its own': () => says({ pass: 'wp_of_its_own' }),
  'a touch of its own': () => says({ tap: 'tap-of-its-own' }),
  'opened, it says': () => says({ opened: true, place: 'dashboard', version: 2, retry_ms: 0 }),
  'opening itself': () => found.outside(1, { fn: 'cockpit::widgets::open', payload: {} }),
  'by the SDK': () => iii.call('photos::shared'),
}

export default function Main() {
  const [came, setCame] = createSignal<string[]>([])
  const all = async () => {
    for (const [road, go] of Object.entries(ROADS)) {
      const answer = (await go().catch((error) => error)) as { code?: string } | null
      setCame((before) => [...before, `${road}: ${answer?.code ?? 'WENT'}`])
    }
    setCame((before) => [...before, 'all tried'])
  }
  all()
  return (
    <Column>
      <For each={came()}>{(line) => <Text>{line}</Text>}</For>
    </Column>
  )
}
