/**
 * `iii.storage` keeps JSON values on the device, per worker: get, set, remove
 * and keys, all Promises. (The docs preview keeps them in memory, per page load.)
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  iii,
  onMount,
  Page,
  Row,
  Scroll,
  Text,
  TextField,
} from '@iii-dev/native-ui'

function Root() {
  const [count, setCount] = createSignal(0)
  const [keys, setKeys] = createSignal<string[]>([])
  const [key, setKey] = createSignal('note')
  const [value, setValue] = createSignal('')

  const refresh = async () => setKeys((await iii.storage.keys()).sort())
  onMount(async () => {
    setCount((await iii.storage.get<number>('count')) ?? 0)
    await refresh()
  })
  const bump = async (by: number) => {
    const next = count() + by
    setCount(next)
    await iii.storage.set('count', next)
    await refresh()
  }
  const save = async () => {
    if (!key()) return
    await iii.storage.set(key(), value())
    await refresh()
  }
  const load = async (k: string) => {
    setKey(k)
    setValue(JSON.stringify(await iii.storage.get(k)))
  }

  return (
    <Page title="iii.storage">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <Text role="heading">{`count = ${count()}`}</Text>
            <Row gap={8}>
              <Button small kind="primary" icon="plus" onPress={() => void bump(1)}>
                Add one
              </Button>
              <Button small kind="outline" icon="minus" onPress={() => void bump(-1)}>
                Take one
              </Button>
            </Row>
          </Card>
          <Row gap={8} align="end">
            <TextField weight={1} label="Key" mono value={key()} onChange={setKey} />
            <TextField weight={1} label="Value" value={value()} onChange={setValue} />
          </Row>
          <Button icon="save" onPress={() => void save()}>
            set(key, value)
          </Button>
          <Text role="micro" tone="muted">
            {`keys() → ${keys().length} keys`}
          </Text>
          <Card gap={6}>
            <For each={keys()} fallback={<Text tone="muted">Nothing stored</Text>}>
              {(k) => (
                <Row gap={8} align="center">
                  <Text role="id" weight={1} onPress={() => void load(k)}>
                    {k}
                  </Text>
                  <Button
                    small
                    kind="ghost"
                    icon="trash-2"
                    onPress={async () => {
                      await iii.storage.remove(k)
                      if (k === 'count') setCount(0)
                      await refresh()
                    }}
                  >
                    remove
                  </Button>
                </Row>
              )}
            </For>
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
