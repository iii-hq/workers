import { describe, expect, it } from 'vitest'
import { WebHost } from '../src/host/host'
import { bundleOf, createInlineVm, settle } from './helpers'

const COUNTER = `
import { Button, Column, createSignal, defineApp, Page, Text } from '@iii-dev/native-ui'
function Counter() {
  const [count, setCount] = createSignal(0)
  return (
    <Page title="Demo">
      <Column gap={12} padding={16}>
        <Text role="title">Count {count()}</Text>
        <Button kind="primary" testTag="add" onPress={() => setCount(count() + 1)}>Add</Button>
      </Column>
    </Page>
  )
}
defineApp({ pages: { root: Counter } })
`

async function start(source: string, options: Partial<ConstructorParameters<typeof WebHost>[0]> = {}) {
  const bundle = await bundleOf(source)
  const host = new WebHost({ bundle, ns: 'test', vm: createInlineVm, watchdogMs: 0, ...options })
  host.start()
  await settle()
  return host
}

function find(host: WebHost, testTag: string) {
  for (const n of host.tree.nodes.values()) if (n.props.get(3) === testTag) return n
  throw new Error(`no ${testTag}`)
}

describe('WebHost', () => {
  it('inits, mounts the root page and round-trips a press', async () => {
    const host = await start(COUNTER)
    const state = host.getState()
    expect(state.failure).toBeNull()
    expect(state.status).toBe('running')
    expect(state.deck.map((c) => c.name)).toEqual(['root'])
    const first = JSON.parse(host.wire.find((w) => w.dir === 'toVm')!.text)
    expect(first[0][0]).toBe(1)
    expect(first[0][1].env.platform).toBe('web')
    expect(first[0][1].catalog).toBe(4)
    expect(first[1]).toEqual([6, 1, 'root', {}])
    const root = host.tree.view(state.roots.get(1)!)!
    expect(root.type).toBe('Page')
    host.emit(find(host, 'add').id, 'press')
    await settle()
    const text = [...host.tree.nodes.values()].find((n) => n.type === 10)!
    expect(text.props.get(16)).toBe('Count 1')
    host.dispose()
  })

  it('draws catalogue 4: an app that needs 5 fails to load as on an older iii app', async () => {
    const host = await start(COUNTER.replace('defineApp({', 'defineApp({ catalog: 5,'))
    expect(host.getState().failure).toEqual({
      kind: 'catalog',
      message: 'Needs a newer iii app: the bundle needs catalogue 5',
    })
    expect(host.wire.filter((w) => w.dir === 'toVm')).toEqual([])
    host.dispose()
  })
})
