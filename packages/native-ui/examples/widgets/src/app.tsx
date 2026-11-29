/**
 * The widgets example (catalogue 4, widget.v1): three widgets with fixed
 * data and every parameter kind, for a host's Home tests and screenshots
 * (README.md lists the testTags). Machine draws S to XL with a per-size
 * limit: Stats with their series as the backdrop, two to a row (three at
 * XL), or at L and XL a chart beside them (a layout parameter shown only at
 * those sizes); Inbox fits a List and repeats with other parameters;
 * Projects takes its project list from `widgets::projects` (a `from`
 * parameter: the host's fake engine answers it). It calls no other engine
 * function.
 */
import {
  Badge,
  Chart,
  Column,
  createEffect,
  createList,
  defineApp,
  defineWidget,
  For,
  List,
  Page,
  param,
  Row,
  Show,
  Stat,
  type StepItem,
  Steps,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

// ── Machine ─────────────────────────────────────────────────────────────────

interface Metric {
  label: string
  value: string
  unit?: string
  icon: string
  hue: 'blue' | 'purple' | 'teal' | 'green' | 'amber' | 'rose'
  series: number[]
}

const wave = (base: number, amp: number, phase: number) =>
  Array.from({ length: 30 }, (_, i) => Math.round(base + amp * Math.sin(i / 3 + phase) + (i % 5) * 0.7))

const METRICS: Record<string, Metric> = {
  cpu: { label: 'CPU', value: '24', unit: '%', icon: 'cpu', hue: 'blue', series: wave(24, 9, 0) },
  ram: { label: 'Memory', value: '18.4', unit: 'GB', icon: 'memory-stick', hue: 'purple', series: wave(58, 3, 1) },
  temp: { label: 'Temperature', value: '61', unit: '°C', icon: 'thermometer', hue: 'amber', series: wave(61, 4, 2) },
  gpu: { label: 'GPU', value: '7', unit: '%', icon: 'gpu', hue: 'teal', series: wave(7, 5, 3) },
  disk: { label: 'Disk', value: '81', unit: 'MB/s', icon: 'hard-drive', hue: 'green', series: wave(40, 30, 4) },
  space: { label: 'Space', value: '61', unit: '%', icon: 'database', hue: 'rose', series: wave(61, 0, 0) },
  net: { label: 'Network', value: '1.2', unit: 'MB/s', icon: 'network', hue: 'blue', series: wave(12, 8, 5) },
  load: { label: 'Load', value: '2.08', icon: 'activity', hue: 'purple', series: wave(2, 1, 6) },
}

const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory, temperature, GPU, disk and network',
  sizes: ['S', 'M', 'L', 'XL'],
  params: {
    metrics: param.many(
      Object.entries(METRICS).map(([value, m]) => ({ value, label: m.label, icon: m.icon })),
      { label: 'Metrics', default: ['cpu', 'ram', 'temp', 'net'], min: 1, max: { S: 1, M: 2, L: 4, XL: 6 } },
    ),
    window: param.one(
      [
        { value: '1m', label: '1 min' },
        { value: '15m', label: '15 min' },
        { value: '1h', label: '1 h' },
        { value: '24h', label: '24 h' },
      ],
      { label: 'History', default: '15m' },
    ),
    // The chart only has room at L and XL: below, the form hides the layout, and the threshold that follows it.
    layout: param.one(
      [
        { value: 'tiles', label: 'Tiles' },
        { value: 'chart', label: 'Chart and tiles' },
      ],
      { label: 'Layout', default: 'tiles', sizes: ['L', 'XL'] },
    ),
    threshold: param.number({
      label: 'CPU warning at',
      min: 50,
      max: 100,
      step: 5,
      unit: '%',
      default: 85,
      when: { layout: 'chart' },
    }),
  },
  view: () => {
    const w = useWidget<typeof machine>()
    const shown = () =>
      w
        .params()
        .metrics.slice(0, w.max('metrics'))
        .map((k) => METRICS[k])
    // A layout kept from L or XL means nothing at S and M.
    const chart = () => (w.size() === 'L' || w.size() === 'XL') && w.params().layout === 'chart'
    const tile = (m: Metric) => (
      <Stat
        weight={1}
        label={m.label}
        value={m.value}
        unit={m.unit}
        icon={m.icon}
        hue={m.hue}
        series={m.series}
        chart="backdrop"
      />
    )
    const plain = (m: Metric) => <Stat weight={1} label={m.label} value={m.value} unit={m.unit} hue={m.hue} />
    const cpuChart = () => (
      <Chart
        weight={1}
        kind="area"
        series={[METRICS.cpu.series, METRICS.gpu.series]}
        legend={['CPU', 'GPU']}
        thresholds={[{ value: w.params().threshold, tone: 'warning', label: `${w.params().threshold}%` }]}
        min={0}
        max={100}
        unit="%"
        height={-1}
      />
    )
    return (
      <Widget subtitle={`workstation · ${w.params().window}`} testTag="machine">
        <Show
          when={chart()}
          fallback={
            // Each row takes its share of the height, and each Stat's backdrop what its text leaves.
            <Column gap={8} weight={1} testTag="machine-stats">
              <For each={inRows(shown(), w.size() === 'XL' ? 3 : 2)}>
                {(row) => (
                  <Row gap={8} weight={1} align="stretch">
                    <For each={row}>{tile}</For>
                  </Row>
                )}
              </For>
            </Column>
          }
        >
          <Show
            when={w.size() === 'XL'}
            fallback={
              <Column gap={8} weight={1} testTag="machine-chart">
                {cpuChart()}
                <Row gap={8} testTag="machine-chart-stats">
                  <For each={shown().slice(0, 2)}>{plain}</For>
                </Row>
              </Column>
            }
          >
            <Row gap={12} weight={1} align="stretch" testTag="machine-chart">
              {cpuChart()}
              <Column gap={8} width={260} testTag="machine-chart-stats">
                <For each={inRows(shown(), 2)}>
                  {(row) => (
                    <Row gap={8}>
                      <For each={row}>{plain}</For>
                    </Row>
                  )}
                </For>
              </Column>
            </Row>
          </Show>
        </Show>
      </Widget>
    )
  },
})

/** `list` in rows of `n`. */
function inRows<T>(list: readonly T[], n: number): T[][] {
  const out: T[][] = []
  for (let i = 0; i < list.length; i += n) out.push(list.slice(i, i + n))
  return out
}

// ── Inbox ───────────────────────────────────────────────────────────────────

interface Ask {
  key: string
  kind: 'question' | 'approval' | 'stopped'
  agent: string
  text: string
  when: string
}

const ASKS: Ask[] = [
  {
    key: 'a1',
    kind: 'question',
    agent: 'Claude · ide',
    text: 'Side by side or stacked for the diff view?',
    when: '2 min',
  },
  { key: 'a2', kind: 'approval', agent: 'Codex · infra', text: 'shell::exec rm -rf dist/', when: '6 min' },
  { key: 'a3', kind: 'question', agent: 'Claude · docs', text: 'Keep the old URLs as redirects?', when: '18 min' },
  {
    key: 'a4',
    kind: 'stopped',
    agent: 'Claude · app',
    text: 'Waiting for your answer since the review',
    when: '40 min',
  },
  { key: 'a5', kind: 'approval', agent: 'Claude · kanban', text: 'github::pr::merge #1952', when: '1 h' },
]

const inbox = defineWidget({
  title: 'Needs you',
  icon: 'inbox',
  blurb: 'Questions, approvals and conversations waiting for you',
  sizes: ['S', 'M', 'L'],
  params: {
    kinds: param.many(
      [
        { value: 'question', label: 'Questions', icon: 'circle-question-mark' },
        { value: 'approval', label: 'Approvals', icon: 'shield-check' },
        { value: 'stopped', label: 'Stopped conversations', icon: 'pause' },
      ],
      { label: 'Show', default: ['question', 'approval', 'stopped'], min: 1 },
    ),
    working: param.toggle({ label: 'Count what is working' }),
    search: param.text({ label: 'Only with', placeholder: 'Any text', maxChars: 40 }),
  },
  view: () => {
    const w = useWidget<typeof inbox>()
    const asks = () =>
      ASKS.filter(
        (a) =>
          w.params().kinds.includes(a.kind) &&
          (!w.params().search || a.text.toLowerCase().includes(w.params().search.toLowerCase())),
      )
    const rows = createList<Ask>({ key: 'key' })
    createEffect(() => rows.set(asks()))
    return (
      <Widget
        subtitle={w.params().working ? 'Chat · 2 working' : 'Chat'}
        badge={String(asks().length)}
        tone={asks().length ? 'attention' : 'default'}
        open="root"
        testTag="inbox"
      >
        <Show
          when={w.size() !== 'S'}
          fallback={
            <Column gap={4}>
              <Text role="display">{String(asks().length)}</Text>
              <Text tone="muted" role="small">
                the oldest waits 1 h
              </Text>
            </Column>
          }
        >
          <List
            source={rows}
            fit
            gap={6}
            testTag="inbox-list"
            templates={[
              (row) => (
                <Column gap={2}>
                  <Row gap={6}>
                    <Badge>{row.kind}</Badge>
                    <Text role="smallStrong" weight={1} maxLines={1}>
                      {row.agent}
                    </Text>
                    <Text role="small" tone="muted">
                      {row.when}
                    </Text>
                  </Row>
                  <Text maxLines={1}>{row.text}</Text>
                </Column>
              ),
            ]}
          />
        </Show>
      </Widget>
    )
  },
})

// ── Projects ────────────────────────────────────────────────────────────────

interface Project {
  name: string
  steps: StepItem[]
  due: string
}

const PROJECTS: Record<string, Project> = {
  'native-ui': {
    name: 'Native UI',
    due: 'Dec 5',
    steps: [
      { title: 'Components', state: 'done' },
      { title: 'Docs', state: 'done' },
      { title: 'Widgets', state: 'active', progress: 0.4 },
      { title: 'ADE', state: 'pending' },
    ],
  },
  system: {
    name: 'System worker',
    due: 'Dec 8',
    steps: [
      { title: 'Linux', state: 'active', progress: 0.6 },
      { title: 'macOS', state: 'pending' },
      { title: 'Widget', state: 'pending' },
    ],
  },
  billing: {
    name: 'Billing v2',
    due: 'Dec 12',
    steps: [
      { title: 'Plans', state: 'done' },
      { title: 'Invoices', state: 'blocked' },
      { title: 'Launch', state: 'pending' },
    ],
  },
}

const projects = defineWidget({
  title: 'Projects',
  icon: 'kanban',
  blurb: 'Projects by milestone, with the next due date',
  sizes: ['S', 'M', 'L', 'XL'],
  params: {
    projects: param.from('widgets::projects', { label: 'Projects', multi: true }),
    order: param.one(
      [
        { value: 'due', label: 'Due date' },
        { value: 'progress', label: 'Progress' },
        { value: 'list', label: 'List order' },
      ],
      { label: 'Order', default: 'due' },
    ),
    done: param.toggle({ label: 'Hide delivered', default: true }),
  },
  view: () => {
    const w = useWidget<typeof projects>()
    const chosen = () => {
      const ids = w.params().projects.length ? w.params().projects : Object.keys(PROJECTS)
      return ids.filter((id) => PROJECTS[id]).map((id) => PROJECTS[id])
    }
    const count = () => ({ S: 1, M: 2, L: 3, XL: 3 })[w.size()]
    return (
      <Widget subtitle="Kanban" badge={`${chosen().length} active`} testTag="projects">
        <Column gap={10}>
          <For each={chosen().slice(0, count())}>
            {(p) => (
              <Column gap={4}>
                <Row gap={6}>
                  <Text role="smallStrong" weight={1}>
                    {p.name}
                  </Text>
                  <Text role="small" tone="muted">
                    {p.due}
                  </Text>
                </Row>
                <Steps items={p.steps} axis="horizontal" compact={w.size() !== 'XL'} />
              </Column>
            )}
          </For>
        </Column>
      </Widget>
    )
  },
})

// ── The app ─────────────────────────────────────────────────────────────────

function Root() {
  return (
    <Page title="Widgets">
      <Column gap={8} padding={16}>
        <Text>Machine, Needs you and Projects: add them on Home.</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root }, widgets: { machine, inbox, projects } })
