/** Catalogue 10: a widget of the Context, in an app whose pages need catalogue 1. */
import {
  Band,
  Blocks,
  createSignal,
  defineApp,
  defineWidget,
  iii,
  Page,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

interface Order {
  name: string
  done: number
  all: number
}

const order = defineWidget({
  title: 'The order',
  icon: 'box',
  places: ['context'],
  context: { of: 'demo::sessions::order', on: 'demo::sessions::on-order-changed', pip: true, reads: ['demo::rates'] },
  text: (o: Order) => `${o.name}, ${o.done} of ${o.all} packed`,
  view: () => {
    const w = useWidget<typeof order>()
    const o = w.known
    // Without the stack, which is another one in every build.
    if (o().name === 'broken') throw Object.assign(new Error('no such order'), { stack: '' })
    const [days, setDays] = createSignal(0)
    iii.call<{ days: number }>('demo::rates', {}).then((r) => setDays(r.days))
    return (
      <Widget>
        <Band padding={16} gap={12}>
          <Text role="strong">
            {o().name}, {w.box().w} wide, {days()} days
          </Text>
          <Blocks
            size="stack"
            columns={3}
            label="Boxes"
            items={Array.from({ length: o().all }, (_, i) => ({ state: i < o().done ? 'done' : 'todo' }) as const)}
          />
          <Band testTag="strip" onPress={() => iii.openUrl(`iii://demo/${o().name}`)}>
            <Text>Open it</Text>
          </Band>
        </Band>
      </Widget>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Orders" /> }, widgets: { order } })
