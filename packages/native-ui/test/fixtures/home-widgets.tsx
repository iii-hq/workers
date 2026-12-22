import {
  createEffect,
  createList,
  createSignal,
  defineApp,
  defineWidget,
  For,
  type IiiError,
  iii,
  List,
  Page,
  param,
  Row,
  Scroll,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

const METRICS = [
  { value: 'cpu', label: 'CPU', icon: 'cpu' },
  { value: 'ram', label: 'Memory', icon: 'memory-stick' },
  { value: 'temp', label: 'Temperature', icon: 'thermometer' },
  { value: 'gpu', label: 'GPU' },
  { value: 'net', label: 'Network' },
  { value: 'space', label: 'Space' },
]

const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory, temperature, GPU and network',
  sizes: ['XL', 'S', 'M', 'L'],
  params: {
    metrics: param.many(METRICS, {
      label: 'Metrics',
      default: ['cpu', 'ram', 'temp', 'net'],
      max: { S: 1, M: 4, L: 6 },
    }),
    window: param.one(['1m', '15m', '1h', '24h'], { label: 'History', default: '15m' }),
    volume: param.from('demo::volumes', { label: 'Volume', when: { metrics: 'space' } }),
    // Only at L and XL; columns only with the grid layout, so it hides with layout too.
    layout: param.one(['tiles', 'grid'], { label: 'Layout', sizes: ['L', 'XL'] }),
    columns: param.number({ label: 'Columns', min: 2, max: 4, default: 2, when: { layout: 'grid' } }),
  },
  view: () => {
    const w = useWidget<typeof machine>()
    return (
      <Widget
        title={`${w.params().layout} × ${w.params().columns}`}
        subtitle={`${w.params().window} · ${w.size()}`}
        badge={String(w.box().w)}
        open="root"
      >
        <Row gap={8}>
          <For each={w.params().metrics.slice(0, w.max('metrics'))}>{(m) => <Stat label={m} value="1" />}</For>
        </Row>
      </Widget>
    )
  },
})

const notes = defineWidget({
  title: 'Notes',
  icon: 'notebook-pen',
  sizes: ['S', 'L'],
  params: {
    pinned: param.toggle({ label: 'Pinned only', default: true }),
    filter: param.text({ label: 'Filter', maxChars: 20, placeholder: 'Any' }),
    count: param.number({ label: 'Count', min: 1, max: 9, default: 3 }),
  },
  view: () => {
    const w = useWidget<typeof notes>()
    const source = createList<{ key: string; title: string }>({ key: 'key' })
    createEffect(() =>
      source.set(Array.from({ length: w.params().count }, (_, i) => ({ key: `n${i}`, title: `Note ${i}` }))),
    )
    const [answers, setAnswers] = createSignal('')
    iii.on('demo::on-ask', {}, async () => {
      const asked: Promise<unknown>[] = [
        iii.ui.confirm({ title: 'Delete the notes?', confirm: 'Delete', destructive: true }),
        iii.ui.actionMenu(null, { actions: [{ label: 'Delete' }] }),
        iii.ui.prompt({ title: 'A name', confirm: 'Save' }),
        iii.openUrl('https://acme.test/notes'),
        iii.share({ text: 'Milk' }),
        iii.saveFile({ data: 'TWlsaw==', mime: 'text/plain', filename: 'notes.txt' }),
      ]
      const said = asked.map((answer) => answer.then(String, (err: IiiError) => err.code))
      setAnswers((await Promise.all(said)).join(', '))
    })
    return (
      <Widget title={w.params().pinned ? 'Pinned' : undefined} subtitle={answers()} tone="attention" testTag="pad">
        <Scroll>
          <List source={source} fit testTag="notes" templates={[(row) => <Text>{row.title}</Text>]} />
        </Scroll>
      </Widget>
    )
  },
})

/** Asks whatever is drawn, and copies the answer. */
iii.on('demo::on-late', {}, () => {
  iii.ui
    .confirm({ title: 'Keep the notes?', confirm: 'Keep' })
    .then(String, (err: IiiError) => err.code)
    .then(iii.clipboard.writeText)
})

/** A view whose root is not a Widget: warned. */
const bare = defineWidget({ title: 'Bare', icon: 'box', sizes: ['S'], view: () => <Text>bare</Text> })

defineApp({
  catalog: 3,
  pages: { root: () => <Page title="Demo" /> },
  widgets: { machine, notes, bare },
})
