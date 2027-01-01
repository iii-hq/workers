/** Widgets of the Context (catalogue 10): one of it alone, one of both places, one that asks for what it may not. */
import {
  Band,
  Blocks,
  Button,
  Column,
  createSignal,
  defineApp,
  defineMessage,
  defineWidget,
  iii,
  Page,
  Text,
  TextField,
  useSurface,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

interface Known {
  name?: string
  done?: number
  all?: number
}

const words = (o: Known) => {
  if (o.name === 'mute') return ''
  return `${o.name ?? 'Nothing'}, ${o.done ?? 0} of ${o.all ?? 0}`
}

function Place() {
  const s = useSurface()
  return (
    <Text testTag="place">
      {s.place} {s.width()} {s.session ?? 'none'}
    </Text>
  )
}

const order = defineWidget({
  title: 'The order',
  icon: 'box',
  places: ['context'],
  context: { of: 'demo::sessions::order', on: 'demo::sessions::on-order-changed', pip: true, reads: ['demo::rates'] },
  text: words,
  view: () => {
    const w = useWidget<typeof order>()
    const [said, setSaid] = createSignal('')
    const [pressed, setPressed] = createSignal(0)
    iii.call<string>('demo::rates', {}).then(setSaid, (e) => iii.reportError(e))
    iii.call('demo::keep', {}).catch((e) => iii.reportError(e))
    if (w.known().name === 'broken') throw new Error('a view that throws')
    return (
      <Widget badge={String(w.known().all ?? '')}>
        <Band testTag="strip" onPress={() => setPressed(pressed() + 1)}>
          <Text testTag="name">
            {w.known().name} {w.size()} {pressed()} {said()}
          </Text>
          <Blocks size="stack" columns={2} testTag="boxes" items={[{ state: 'done', face: true }, { state: 'todo' }]} />
          <Place />
          <Button testTag="keep" onPress={() => iii.call('demo::keep', {}).catch((e) => iii.reportError(e))}>
            Keep
          </Button>
          <Button testTag="web" onPress={() => iii.openUrl('https://acme.test').catch((e) => iii.reportError(e))}>
            Web
          </Button>
        </Band>
      </Widget>
    )
  },
})

const both = defineWidget({
  title: 'Both',
  icon: 'box',
  sizes: ['S', 'M'],
  places: ['context', 'dashboard'],
  context: { of: 'demo::sessions::both' },
  text: words,
  view: () => {
    const w = useWidget<typeof both>()
    return (
      <Widget>
        <Column testTag="both">
          <Text testTag="place-both">
            {w.place} {w.size()} {JSON.stringify(w.known())}
          </Text>
          <TextField value="typed" />
        </Column>
      </Widget>
    )
  },
})

const file = defineMessage({
  id: 'file',
  of: ['demo::put'],
  params: () => ({}),
  text: () => 'A file',
  view: () => <Text>a file</Text>,
})

defineApp({ pages: { root: () => <Page title="Demo" /> }, widgets: { order, both }, messages: [file] })
