/**
 * Catalogue 4, a widget (widget.v1): the app declares "load" with a size
 * list and four parameters, one of them (chart) shown only at M and L
 * (sizes); ready carries the declaration. The host mounts it in a cell
 * (mount with a surface), changes the cell (surface) and the parameters
 * (params) without a remount, and unmounts it. The view is a Widget (42)
 * with a subtitle, a badge, a tone and the page a tap opens; its body is a
 * Row of Stats, their series as the backdrop (Stat.chart, 26) unless the
 * chart parameter says under, and a List with fit (24). At S the Stats keep
 * the backdrop whatever chart holds: the form hides it there, and it keeps
 * its value.
 */
import {
  createEffect,
  createList,
  defineApp,
  defineWidget,
  For,
  List,
  Page,
  param,
  Row,
  Stat,
  type StatChart,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

const load = defineWidget({
  title: 'Load',
  icon: 'gauge',
  blurb: 'How busy the machine is',
  sizes: ['S', 'M', 'L'],
  params: {
    metrics: param.many(
      [
        { value: 'cpu', label: 'CPU' },
        { value: 'ram', label: 'Memory' },
        { value: 'gpu', label: 'GPU' },
      ],
      { label: 'Metrics', default: ['cpu', 'ram'], max: { S: 1, M: 2, L: 3 } },
    ),
    window: param.one(['1m', '15m'], { label: 'History', default: '15m' }),
    top: param.toggle({ label: 'Top processes', default: false }),
    chart: param.one(
      [
        { value: 'backdrop', label: 'Behind the value' },
        { value: 'under', label: 'Under the value' },
      ],
      { label: 'Chart', default: 'backdrop', sizes: ['M', 'L'] },
    ),
  },
  view: () => {
    const w = useWidget<typeof load>()
    const rows = createList<{ key: string; name: string }>({ key: 'key' })
    createEffect(() => rows.set(w.params().top ? [{ key: 'p1', name: 'cargo' }] : []))
    return (
      <Widget
        subtitle={w.params().window}
        badge={w.size()}
        tone="attention"
        open="detail"
        openParams={{ from: 'widget' }}
      >
        <Row gap={8} weight={1} align="stretch">
          <For each={w.params().metrics.slice(0, w.max('metrics'))}>
            {(m) => (
              <Stat
                weight={1}
                label={m}
                value="42"
                unit="%"
                series={[30, 42, 38, 42]}
                chart={w.size() === 'S' ? 'backdrop' : (w.params().chart as StatChart)}
              />
            )}
          </For>
        </Row>
        <List source={rows} fit templates={[(row) => <Text>{row.name}</Text>]} />
      </Widget>
    )
  },
})

defineApp({
  catalog: 3,
  pages: { root: () => <Page title="Machine" />, detail: () => <Page title="Detail" /> },
  widgets: { load },
})
