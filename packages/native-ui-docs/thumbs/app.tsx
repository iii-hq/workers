/**
 * The catalogue's thumbnails: one small scene per component, each the root of its own page (`thumb-<Type>`,
 * the type's name as written in catalog.json). The build (scripts/build-examples.mjs) runs this app in the
 * SDK's test host, mounts every page and keeps each one's tree in src/generated/thumbs.json; the catalogue
 * draws those trees with the web port's components (NativeUiStill), with no VM in the browser.
 *
 * A scene fits a pane about 280 × 160 px; the page-level ones (Page, ListDetail, Sheet) are drawn as a
 * whole window, scaled down. Timestamps are written against `CLOCK`, which the build reads back so the
 * site can keep "5 minutes ago" true when it is read.
 */
import {
  Avatar,
  Badge,
  Blocks,
  type Bound,
  Box,
  Button,
  Canvas,
  Card,
  Chart,
  Checkbox,
  Chip,
  CodeView,
  Column,
  Compare,
  Countdown,
  createList,
  Divider,
  defineApp,
  defineWidget,
  EmptyState,
  Gauge,
  HeatGrid,
  HtmlView,
  type Hue,
  Icon,
  IconButton,
  Image,
  type JSX,
  type KnownIcon,
  Lanes,
  List,
  ListDetail,
  ListRow,
  Markdown,
  MessageField,
  Meter,
  Page,
  type Part,
  Pin,
  Progress,
  RemoteScreen,
  Ring,
  Road,
  Row,
  Scroll,
  Segmented,
  Sentence,
  Sheet,
  Slider,
  Spacer,
  Spine,
  Spinner,
  Stat,
  StatusDot,
  StatusPanel,
  Steps,
  Switch,
  Text,
  TextField,
  Tiles,
  Timeline,
  Timestamp,
  Waveform,
  Widget,
} from '@iii-dev/native-ui'

/** The clock the timestamps are written against (the build reads it from `thumb-clock`). */
const CLOCK = Date.now()
const MIN = 60_000

const SCENE =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAgCAIAAADbtmxLAAABjklEQVR42u2UzUrDQBSFzwu4i08jiCCCCIIIIggiWLWW1p/6Uy3Wol246EJERESKiEjowoULF3kIn+cuXAkNmUxuJjNp4sAshG9V7jnz5U4TTPXIKTB9TU6BmStyCsx2ySkwd0lOgfkOOQUWLsgqP9+TMsZ5LLbJHswmRB/B0jlZQmkToklh+YxsoLEJyQpipUU2MAplBbF6SjYwCmUFsXZMNjAKZQWxfkQ2MAplBbHRJEtobDQpbB6SPZQ2+gi29skqzMY4j+oeOQVqDfpDvMBnjNuARp3KExt8vXFGv+evwkGNSpLw+HzhSFp52tDcpcLEWxHHfzxzklrGTniBf1KlAsSLkT2GjxymNXoGTS3EUGuHcsIXI3u833OYlnSDynKwofY2aUj8c8ViZI/XWw7TSt5g+gikh7zA71QoZKJeYSgWI3sM+pxIS10VvZ7iRCiueTSXzie65MXIHk83nEHfUCUtwgt8pK9Zn090ia2I4x96MmNURR8OiGvOH1bUCYm7bkjhKpTxsMG/kIlfLU1hfMmYz0IAAAAASUVORK5CYII='

function Thumb(props: { name: string; children: JSX.Element; gap?: number; align?: 'start' | 'center' | 'stretch' }) {
  return (
    <Column testTag={`thumb-${props.name}`} gap={props.gap ?? 10} align={props.align ?? 'stretch'}>
      {props.children}
    </Column>
  )
}

// ── Layout ──────────────────────────────────────────────────────────────────

function Block(props: { label: string; weight?: number }) {
  return (
    <Card padding={[6, 10]} weight={props.weight}>
      <Text role="small" tone="secondary">
        {props.label}
      </Text>
    </Card>
  )
}

const ColumnThumb = () => (
  <Thumb name="Column" gap={6}>
    <Block label="Header" />
    <Block label="Body" />
    <Block label="Footer" />
  </Thumb>
)

const RowThumb = () => (
  <Thumb name="Row">
    <Row gap={6}>
      <Block label="Fixed" />
      <Block label="weight 1" weight={1} />
      <Block label="Fixed" />
    </Row>
  </Thumb>
)

const BoxThumb = () => (
  <Thumb name="Box" align="center">
    <Box contentAlign="topEnd">
      <Image src={SCENE} fit="cover" width={150} height={96} radius={12} />
      <Badge variant="accent" padding={6}>
        New
      </Badge>
    </Box>
  </Thumb>
)

const ScrollThumb = () => (
  <Thumb name="Scroll" gap={8}>
    <Text role="micro" tone="muted">
      Scrolls sideways
    </Text>
    <Scroll axis="horizontal" gap={6}>
      {['All', 'Open', 'In review', 'Merged', 'Closed', 'Drafts'].map((label, i) => (
        <Chip selected={i === 1}>{label}</Chip>
      ))}
    </Scroll>
    <Divider />
    <Text role="small" tone="muted">
      Pull to refresh in a vertical one
    </Text>
  </Thumb>
)

const SpacerThumb = () => (
  <Thumb name="Spacer" gap={8}>
    <Card padding={[8, 12]}>
      <Row align="center">
        <Text role="strong">Deploy</Text>
        <Spacer weight={1} />
        <Button small kind="primary">
          Run
        </Button>
      </Row>
    </Card>
    <Text role="small" tone="muted" align="center">
      A weighted Spacer takes the room left
    </Text>
  </Thumb>
)

const DividerThumb = () => (
  <Thumb name="Divider" gap={8}>
    <Text>Notifications</Text>
    <Divider />
    <Text>Privacy</Text>
    <Divider inset={16} />
    <Text tone="muted">About</Text>
  </Thumb>
)

// ── Content ─────────────────────────────────────────────────────────────────

const TextThumb = () => (
  <Thumb name="Text" gap={4}>
    <Text role="micro" tone="muted">
      In review
    </Text>
    <Text role="title">Project Atlas</Text>
    <Text tone="secondary">3 tickets wait for you</Text>
    <Text role="idSmall" tone="muted">
      KAN-128 · 4 min ago
    </Text>
  </Thumb>
)

const IconThumb = () => (
  <Thumb name="Icon" align="center" gap={14}>
    <Row gap={18} align="center">
      <Icon name="globe" size={18} tone="muted" />
      <Icon name="bot" size={22} />
      <Icon name="folder-git-2" size={22} tone="success" />
      <Icon name="triangle-alert" size={22} tone="warning" />
    </Row>
    <Row gap={14} align="center">
      {(['blue', 'purple', 'teal', 'green', 'amber', 'rose'] as const).map((hue) => (
        <Icon name="flag" size={20} hue={hue} />
      ))}
    </Row>
  </Thumb>
)

const BadgeThumb = () => (
  <Thumb name="Badge" align="center" gap={10}>
    <Row gap={6}>
      <Badge>Draft</Badge>
      <Badge variant="ok" icon="circle-check">
        Passed
      </Badge>
      <Badge variant="warn">Queued</Badge>
      <Badge variant="alert">Failed</Badge>
    </Row>
    <Row gap={6}>
      <Badge hue="purple">claude</Badge>
      <Badge hue="teal">codex</Badge>
      <Badge variant="accent">12</Badge>
    </Row>
  </Thumb>
)

const StatusDotThumb = () => (
  <Thumb name="StatusDot" gap={8} align="center">
    {(
      [
        ['ok', 'Running'],
        ['warn', 'Waiting for you'],
        ['alert', 'Failed'],
        ['ink', 'Idle'],
      ] as const
    ).map(([tone, label]) => (
      <Row gap={10} align="center" width={150}>
        <StatusDot tone={tone} pulse={tone === 'warn'} />
        <Text role="small">{label}</Text>
      </Row>
    ))}
  </Thumb>
)

const SpinnerThumb = () => (
  <Thumb name="Spinner" align="center" gap={14}>
    <Row gap={16} align="center">
      <Spinner size={12} />
      <Spinner size={16} />
      <Spinner size={20} tone="accent" />
      <Spinner size={28} />
    </Row>
    <Row gap={8} align="center">
      <Spinner size={14} tone="muted" />
      <Text role="small" tone="muted">
        Indexing the worktree…
      </Text>
    </Row>
  </Thumb>
)

const ProgressThumb = () => (
  <Thumb name="Progress" gap={12}>
    <Column gap={4}>
      <Row>
        <Text role="small" weight={1}>
          Uploading
        </Text>
        <Text role="idSmall" tone="muted">
          68%
        </Text>
      </Row>
      <Progress value={0.68} />
    </Column>
    <Progress value={0.9} tone="success" />
    <Progress value={0.35} tone="warning" />
    <Progress value={null} />
  </Thumb>
)

const EmptyStateThumb = () => (
  <Thumb name="EmptyState">
    <EmptyState icon="inbox" title="No messages" description="New ones show up here." />
  </Thumb>
)

const ImageThumb = () => (
  <Thumb name="Image" align="center">
    <Row gap={10} align="center">
      <Image src={SCENE} fit="cover" width={120} height={84} radius={12} />
      <Column gap={10}>
        <Image src={SCENE} fit="cover" width={36} height={36} radius={18} />
        <Image src={SCENE} fit="cover" width={36} height={36} radius={6} />
      </Column>
    </Row>
  </Thumb>
)

const StatusPanelThumb = () => (
  <Thumb name="StatusPanel" gap={8}>
    <StatusPanel variant="warn" headline="The engine is slow" detail="Calls take more than 2 s." />
    <StatusPanel variant="success" headline="Deployed" />
  </Thumb>
)

const MarkdownThumb = () => (
  <Thumb name="Markdown">
    <Markdown dense>
      {
        '### Release notes\n\n- **Charts** with a readout\n- `Checkbox` with a mixed state\n\nSee [the catalogue](https://iii.dev/components).'
      }
    </Markdown>
  </Thumb>
)

// ── People, time and code ───────────────────────────────────────────────────

const AvatarThumb = () => (
  <Thumb name="Avatar" align="center" gap={14}>
    <Row gap={8} align="center">
      <Avatar name="Ada Lovelace" />
      <Avatar name="Grace Hopper" status="ok" />
      <Avatar name="Linus" />
      <Avatar name="Claude" icon="bot" hue="purple" status="warn" />
      <Avatar name="Codex" icon="square-terminal" hue="green" shape="rounded" />
    </Row>
    <Row gap={10} align="center">
      <Avatar name="Margaret Hamilton" size={20} />
      <Avatar name="Alan Turing" size={32} />
      <Avatar name="Barbara Liskov" size={44} status="alert" />
    </Row>
  </Thumb>
)

const TimestampThumb = () => (
  <Thumb name="Timestamp" gap={6}>
    {(
      [
        ['relative', 5 * MIN],
        ['relative', 3 * 24 * 60 * MIN],
        ['short', 3 * 60 * MIN],
        ['elapsed', 65_000],
        ['dateTime', 26 * 60 * MIN],
      ] as const
    ).map(([style, ago]) => (
      <Row align="center">
        <Text role="small" tone="muted" weight={1}>
          {style}
        </Text>
        <Timestamp at={CLOCK - ago} style={style} role="small" />
      </Row>
    ))}
  </Thumb>
)

const CodeViewThumb = () => (
  <Thumb name="CodeView">
    <CodeView language="tsx" lineNumbers startLine={12} highlight={[14]}>
      {`function Counter() {
  const [n, setN] = signal(0)
  const add = () => setN(n() + 1)
  return <Button onPress={add}>
    Count {n()}
  </Button>
}`}
    </CodeView>
  </Thumb>
)

// ── Inputs ──────────────────────────────────────────────────────────────────

const ButtonThumb = () => (
  <Thumb name="Button" align="center" gap={10}>
    <Row gap={8}>
      <Button kind="primary" icon="rocket">
        Deploy
      </Button>
      <Button kind="outline">Cancel</Button>
    </Row>
    <Row gap={8}>
      <Button small kind="secondary">
        Secondary
      </Button>
      <Button small kind="ghost">
        Ghost
      </Button>
      <Button small kind="destructive">
        Delete
      </Button>
    </Row>
  </Thumb>
)

const IconButtonThumb = () => (
  <Thumb name="IconButton" align="center">
    <Row gap={8}>
      <IconButton icon="star" label="Star" active tone="attention" />
      <IconButton icon="bell" label="Notifications" />
      <IconButton icon="share" label="Share" />
      <IconButton icon="ellipsis" label="More" />
      <IconButton icon="trash-2" label="Delete" tone="danger" />
    </Row>
  </Thumb>
)

const TextFieldThumb = () => (
  <Thumb name="TextField" gap={10}>
    <TextField label="Name" value="Ada Lovelace" />
    <TextField placeholder="Search the catalogue" leadingIcon="search" />
  </Thumb>
)

const WRITTEN = '**0.9.3** goes out on the 14th, @Bia'

const MessageFieldThumb = () => (
  <Thumb name="MessageField">
    <Card kind="raised">
      <MessageField
        padding={[14, 18, 8, 18]}
        value={WRITTEN}
        look={[
          { from: 0, to: 2, as: 'mark' },
          { from: 2, to: 7, as: 'strong' },
          { from: 7, to: 9, as: 'mark' },
          { from: WRITTEN.length - 4, to: WRITTEN.length, as: 'name' },
        ]}
      />
      <Row gap={4} padding={[2, 10, 10, 10]}>
        <IconButton icon="plus" label="Add" />
        <Spacer weight={1} />
        <IconButton icon="arrow-up" label="Send" active />
      </Row>
    </Card>
  </Thumb>
)

const SwitchThumb = () => (
  <Thumb name="Switch">
    <Card gap={8} padding={[10, 12]}>
      <Switch label="Wi-Fi" checked />
      <Divider />
      <Switch label="Sync over cellular" />
    </Card>
  </Thumb>
)

const SegmentedThumb = () => (
  <Thumb name="Segmented" gap={12}>
    <Segmented options={['Day', 'Week', 'Month']} selected={1} />
    <Segmented options={['List', 'Board', 'Chart']} icons={['list', 'kanban', 'chart-line']} selected={0} />
  </Thumb>
)

const ChipThumb = () => (
  <Thumb name="Chip" align="center" gap={10}>
    <Row gap={6}>
      <Chip selected icon="funnel">
        Open
      </Chip>
      <Chip>Merged</Chip>
      <Chip>Closed</Chip>
    </Row>
    <Row gap={6}>
      <Chip hue="purple" icon="bot" selected>
        claude
      </Chip>
      <Chip hue="teal" icon="bot">
        codex
      </Chip>
      <Chip tone="success">ok</Chip>
    </Row>
  </Thumb>
)

const CheckboxThumb = () => (
  <Thumb name="Checkbox" gap={2}>
    <Checkbox indeterminate>All tasks</Checkbox>
    <Checkbox checked strike>
      Write the contract
    </Checkbox>
    <Checkbox checked strike>
      Android host
    </Checkbox>
    <Checkbox>Web port</Checkbox>
  </Thumb>
)

// ── Collections ─────────────────────────────────────────────────────────────

interface Run {
  id: number
  title: string
  subtitle: string
  status: string
  variant: 'ok' | 'warn' | 'alert'
}

const RUNS: Run[] = [
  { id: 1, title: 'Run #2041', subtitle: 'main · push', status: 'passed', variant: 'ok' },
  { id: 2, title: 'Run #2040', subtitle: 'feat/charts · pr', status: 'queued', variant: 'warn' },
  { id: 3, title: 'Run #2039', subtitle: 'main · nightly', status: 'failed', variant: 'alert' },
  { id: 4, title: 'Run #2038', subtitle: 'main · push', status: 'passed', variant: 'ok' },
]

const ListThumb = () => {
  const runs = createList<Run>({ key: 'id', items: RUNS })
  return (
    <Thumb name="List">
      <List
        height={160}
        source={runs}
        dividers
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              icon="circle-play"
              trailing={<Badge variant={row.variant}>{row.status}</Badge>}
            />
          ),
        ]}
      />
    </Thumb>
  )
}

const ListRowThumb = () => (
  <Thumb name="ListRow" gap={0}>
    <ListRow title="Settings" subtitle="Theme, keys, accounts" icon="settings" chevron />
    <Divider />
    <ListRow title="feat/charts" subtitle="3 commits ahead" icon="git-branch" trailing={<Badge hue="teal">PR</Badge>} />
  </Thumb>
)

const CardThumb = () => (
  <Thumb name="Card" gap={8}>
    <Card tone="attention" gap={6} padding={[10, 12]}>
      <Row gap={8} align="center">
        <Avatar name="Claude" icon="bot" hue="purple" size={22} />
        <Text role="smallStrong" weight={1}>
          Stack the bars, or side by side?
        </Text>
      </Row>
      <Row gap={6}>
        <Button small kind="primary">
          Side by side
        </Button>
        <Button small kind="outline">
          Stacked
        </Button>
      </Row>
    </Card>
    <Card padding={[8, 12]}>
      <Text role="small" tone="secondary">
        A plain card
      </Text>
    </Card>
  </Thumb>
)

interface Ticket {
  id: string
  title: string
  owner: string
}

const LanesThumb = () => {
  const lanes = [['Fix the toast queue', 'Waveform seek'], ['Chart readout'], ['Steps', 'Gauge', 'Meter']].map(
    (titles, lane) =>
      createList<Ticket>({
        key: 'id',
        items: titles.map((title, n) => ({ id: `${lane}-${n}`, title, owner: 'claude' })),
      }),
  )
  return (
    <Thumb name="Lanes">
      <Lanes height={160} titles={['To do', 'Doing', 'Done']} counts={['2', '1', '3']} selected={0}>
        {lanes.map((source) => (
          <List source={source} dividers templates={[(row) => <ListRow title={row.title} icon="ticket" />]} />
        ))}
      </Lanes>
    </Thumb>
  )
}

// ── Data ────────────────────────────────────────────────────────────────────

const LATENCY = [212, 198, 205, 190, 230, 251, 240, 222, 210, 196, 188, 192, 185, 179, 182, 176, 190, 184, 181, 182]

const StatThumb = () => (
  <Thumb name="Stat" gap={8}>
    <Stat label="p95 latency" value="182" unit="ms" icon="timer" delta="-12%" deltaTone="success" series={LATENCY} />
  </Thumb>
)

const ChartThumb = () => (
  <Thumb name="Chart">
    <Chart
      kind="area"
      height={128}
      series={[LATENCY, LATENCY.map((v) => Math.round(v * 0.45 + 20))]}
      legend={['api', 'db']}
      thresholds={[{ value: 245, tone: 'danger', label: 'SLO' }]}
      unit="ms"
    />
  </Thumb>
)

const GaugeThumb = () => (
  <Thumb name="Gauge" align="center">
    <Row gap={10} align="center">
      <Gauge value={0.42} label="CPU" size={60} />
      <Gauge value={0.86} label="Memory" thresholds={[0.8, 0.95]} size={60} />
      <Gauge kind="half" value={0.64} text="$64" label="of $100" hue="amber" size={84} />
    </Row>
  </Thumb>
)

const MeterThumb = () => (
  <Thumb name="Meter" gap={16}>
    <Meter values={[38, 21, 12]} labels={['Worktrees', 'Logs', 'Cache']} max={100} legend />
    <Meter values={[5, 3, 2]} hues={['green', 'amber', 'rose']} thickness={12} />
  </Thumb>
)

const StepsThumb = () => (
  <Thumb name="Steps">
    <Steps
      items={[
        { title: 'Plan', detail: 'Agreed on Nov 27', state: 'done' },
        { title: 'Build', detail: 'Android and Apple', state: 'active', progress: 0.6 },
        { title: 'Ship', state: 'pending' },
      ]}
    />
  </Thumb>
)

const PEAKS = Array.from({ length: 160 }, (_, i) => {
  const v = Math.abs(Math.sin(i * 0.37) * 0.6 + Math.sin(i * 0.11) * 0.35)
  return i > 70 && i < 82 ? 0.04 : Math.min(1, 0.12 + v)
})

const WaveformThumb = () => (
  <Thumb name="Waveform" gap={8}>
    <Waveform peaks={PEAKS} progress={0.36} markers={[0.62]} height={56} />
    <Row>
      <Text role="idSmall" tone="muted" weight={1}>
        0:42
      </Text>
      <Text role="idSmall" tone="muted">
        1:58
      </Text>
    </Row>
  </Thumb>
)

// ── Pages and overlays ──────────────────────────────────────────────────────

interface Mail {
  id: number
  from: string
  subject: string
  selected: boolean
}

const MAILS: Mail[] = [
  { id: 1, from: 'Grace Hopper', subject: 'The compiler works', selected: true },
  { id: 2, from: 'Ada Lovelace', subject: 'Notes on the engine', selected: false },
  { id: 3, from: 'Alan Turing', subject: 'On computable numbers', selected: false },
  { id: 4, from: 'Linus', subject: 'Re: the merge window', selected: false },
]

const mailRow = (row: Bound<Mail>) => (
  <ListRow title={row.from} subtitle={row.subject} icon="mail" selected={row.selected} />
)

const PageThumb = () => (
  <Page
    testTag="thumb-Page"
    title="Inbox"
    subtitle="4 unread"
    actions={
      <>
        <IconButton icon="search" label="Search" />
        <IconButton icon="plus" label="New" />
      </>
    }
  >
    <List
      source={createList<Mail>({ key: 'id', items: MAILS.map((m) => ({ ...m, selected: false })) })}
      dividers
      templates={[mailRow]}
    />
  </Page>
)

const ListDetailThumb = () => (
  <Page testTag="thumb-ListDetail" title="Inbox">
    <ListDetail
      weight={1}
      listTitle="Messages"
      showDetail
      list={<List source={createList<Mail>({ key: 'id', items: MAILS })} dividers templates={[mailRow]} />}
      detail={
        <Column gap={12} padding={16}>
          <Row gap={10} align="center">
            <Avatar name="Grace Hopper" size={32} />
            <Column weight={1}>
              <Text role="strong">Grace Hopper</Text>
              <Text role="small" tone="muted">
                The compiler works
              </Text>
            </Column>
          </Row>
          <Text tone="secondary">It took the whole night, but the first program compiled and ran.</Text>
        </Column>
      }
    />
  </Page>
)

const SheetThumb = () => (
  <Page testTag="thumb-Sheet" title="Board">
    <Column gap={10} padding={16}>
      <ListRow title="Fix the toast queue" icon="ticket" />
      <ListRow title="Chart readout" icon="ticket" />
    </Column>
    <Sheet open title="New ticket">
      <Column gap={12} padding={16}>
        <TextField label="Title" value="Waveform seek" />
        <Row gap={8} justify="end">
          <Button kind="ghost">Cancel</Button>
          <Button kind="primary">Save</Button>
        </Row>
      </Column>
    </Sheet>
  </Page>
)

const RemoteScreenThumb = () => (
  <Thumb name="RemoteScreen">
    <RemoteScreen height={150} session="demo" placeholder="A remote browser's screen" />
  </Thumb>
)

/** A widget's frame as a page draws it (no cell): the header and two Stats. */
const WidgetScene = () => (
  <Widget title="Machine" subtitle="workstation · 15m" badge="24%">
    <Row gap={8}>
      <Stat weight={1} label="CPU" value="24" unit="%" hue="blue" />
      <Stat weight={1} label="Memory" value="18.4" unit="GB" hue="purple" />
    </Row>
  </Widget>
)

const WidgetThumb = () => (
  <Thumb name="Widget">
    <WidgetScene />
  </Thumb>
)

/** The clock the timestamps were written against, for the build. */
const ClockThumb = () => (
  <Column testTag="thumb-clock">
    <Text>{String(CLOCK)}</Text>
  </Column>
)

// ── The canvas (catalogue 7), and a page in its box ─────────────────────────

const shot = (path: string) => ({ fn: 'docs::shots::file', payload: { path }, key: 'thumb' })

const CanvasThumb = () => (
  <Thumb name="Canvas">
    <Canvas
      height={150}
      label="Checkout, 4 screens"
      boards={['cart', 'address', 'pay', 'done'].map((id, i) => ({
        id,
        x: i * 430,
        y: 0,
        w: 390,
        h: 844,
        state: id === 'pay' ? 'drawing' : 'ready',
        files: [{ w: 585, ...shot(`${id}.webp`) }],
      }))}
      selected="address"
    />
  </Thumb>
)

const CompareThumb = () => (
  <Thumb name="Compare" align="center">
    <Compare
      height={150}
      width={250}
      mode="side"
      label="Payment, round 3 and now"
      beforeLabel="Round 3"
      afterLabel="Now"
      before={shot('pay-3.webp')}
      after={shot('pay-4.webp')}
      aspect={390 / 844}
    />
  </Thumb>
)

const BlocksThumb = () => (
  <Thumb name="Blocks">
    <Text role="strong">Round 4</Text>
    <Blocks
      size="tile"
      label="2 of 5 screens are drawn"
      items={[{}, {}, { state: 'doing', w: 2 }, { state: 'todo' }, { state: 'todo' }]}
    />
    <Text role="small" tone="secondary">
      2 of 5 drawn
    </Text>
  </Thumb>
)

const PinThumb = () => (
  <Thumb name="Pin" gap={6}>
    <Row gap={10} align="center">
      <Pin n={1} state="done" />
      <Text>The total goes above the button</Text>
    </Row>
    <Row gap={10} align="center">
      <Pin n={2} state="doing" />
      <Text>Say when the order arrives</Text>
    </Row>
    <Row gap={10} align="center">
      <Pin n={3} />
      <Text>A larger map</Text>
    </Row>
  </Thumb>
)

const HtmlViewThumb = () => (
  <Thumb name="HtmlView">
    <HtmlView height={150} label="Checkout" src={shot('cart.html')} page={{ w: 640, h: 380, radius: 24 }} />
  </Thumb>
)

// ── What is made of parts, and when it lands (catalogue 8) ──────────────────

const DAY = 24 * 60 * MIN
const parts = (done: number, review: number, doing: number, todo: number): Part[] => [
  { state: 'done', value: done },
  { state: 'review', value: review },
  { state: 'doing', value: doing },
  { state: 'todo', value: todo },
]

const RingThumb = () => (
  <Thumb name="Ring" align="center">
    <Ring
      label="24 of 44 done"
      size={136}
      hue="blue"
      parts={parts(24, 3, 4, 13)}
      arcs={[parts(14, 0, 0, 0), parts(7, 1, 3, 1), parts(3, 1, 1, 4), parts(0, 1, 0, 8)].map((p, i) => ({
        id: String(i),
        label: `Milestone ${i + 1}`,
        parts: p,
      }))}
      text="55"
      unit="%"
      detail="24 of 44"
    />
  </Thumb>
)

const RoadThumb = () => (
  <Thumb name="Road" gap={14}>
    <Row justify="spaceBetween">
      <Text role="strong">Signed payloads</Text>
      <Text role="small" tone="attention">
        2 days late
      </Text>
    </Row>
    <Road
      label="Due in 5 days, lands 2 days late"
      hue="blue"
      from={CLOCK - 14 * DAY}
      due={CLOCK + 5 * DAY}
      lands={CLOCK + 7 * DAY}
      words={{ now: 'Today', due: 'Due', lands: 'Lands' }}
    />
  </Thumb>
)

const TilesThumb = () => (
  <Thumb name="Tiles">
    <Tiles
      gap={6}
      ids={['a', 'b', 'c', 'd', 'e']}
      layouts={[
        {
          rows: [
            { cells: [{ w: 2, tiles: ['a'] }, { tiles: ['b'] }], height: 70 },
            { each: ['c', 'd', 'e'], min: 60 },
          ],
        },
      ]}
    >
      <Block label="For you" />
      <Block label="Week" />
      <Block label="One" />
      <Block label="Two" />
      <Block label="Three" />
    </Tiles>
  </Thumb>
)

const SpineThumb = () => (
  <Thumb name="Spine">
    <Spine
      gap={8}
      items={[
        { mark: 'now', label: 'Today' },
        { mark: 'due', label: 'Friday', detail: '3 days' },
        { mark: 'due', label: 'Monday', detail: '6 days' },
      ]}
    >
      <Text role="small">7 agents are working</Text>
      <Block label="Signed payloads" />
      <Block label="Last details" />
    </Spine>
  </Thumb>
)

const TimelineThumb = () => (
  <Thumb name="Timeline">
    <Timeline
      from={CLOCK - 20 * DAY}
      to={CLOCK + 16 * DAY}
      zone="UTC"
      now
      nowLabel="Today"
      tracks={[
        {
          id: 'webhooks',
          label: 'Webhooks v2',
          hue: 'blue',
          spans: [
            { id: 'retry', from: CLOCK - 20 * DAY, to: CLOCK - 15 * DAY, parts: parts(1, 0, 0, 0) },
            {
              id: 'signed',
              from: CLOCK - 14 * DAY,
              to: CLOCK + 5 * DAY,
              due: CLOCK + 5 * DAY,
              lands: CLOCK + 10 * DAY,
              parts: parts(7, 1, 3, 1),
              label: 'Signed',
            },
          ],
        },
      ]}
    />
  </Thumb>
)

const HeatGridThumb = () => (
  <Thumb name="HeatGrid" align="center">
    <HeatGrid
      width={250}
      a11yLabel="Tickets done each day"
      rows={['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']}
      columns={Array.from({ length: 13 }, (_, i) => `week ${i + 1}`)}
      cells={Array.from({ length: 91 }, (_, i) => ({
        r: i % 7,
        c: Math.floor(i / 7),
        level: i % 7 > 4 ? 0 : ((i * 5) % 8) / 8,
      }))}
      cell={14}
      hue="green"
    />
  </Thumb>
)

const SentenceThumb = () => (
  <Thumb name="Sentence">
    <Sentence
      parts={[
        'With',
        { id: 'agents', text: '4 agents', step: true },
        'it lands on',
        { id: 'day', text: 'Jan 9' },
        ',',
        { text: '4 days late', tone: 'attention' },
        '.',
      ]}
      onChange={() => {}}
      onSelect={() => {}}
    />
  </Thumb>
)

const SliderThumb = () => (
  <Thumb name="Slider" gap={18}>
    <Slider value={21} min={16} max={28} step={0.5} hue="amber" marks={[18, 24]} label="21°" a11yLabel="Temperature" />
    <Slider value={0.3} min={0} max={1} step={0.1} hue="purple" label="30%" a11yLabel="Volume" />
  </Thumb>
)

const CountdownThumb = () => (
  <Thumb name="Countdown" align="center" gap={2}>
    <Countdown until={CLOCK + 9 * 60 * MIN + 23 * MIN} size={52} />
    <Text role="small" tone="muted">
      until the doors open
    </Text>
  </Thumb>
)

// ── What the web port doesn't draw ──────────────────────────────────────────

/** A static card (its icon, what it does, and who draws it) in place of a scene, made of pieces the web port draws. */
function NativeOnly(props: { name: string; icon: KnownIcon; hue: Hue; caption: string; catalog: number }) {
  return (
    <Thumb name={props.name} align="center" gap={10}>
      <Icon name={props.icon} size={28} hue={props.hue} />
      <Text role="small" tone="secondary" align="center" maxLines={2}>
        {props.caption}
      </Text>
      <Badge variant="accent">{`Catalogue ${props.catalog} · drawn by the iii app`}</Badge>
    </Thumb>
  )
}

const NATIVE_ONLY: [number, string, KnownIcon, Hue, string][] = [
  [5, 'TimePicker', 'calendar-clock', 'teal', "The platform's time and date picker, in place"],
  [5, 'DataGrid', 'table-2', 'blue', 'A table of many rows that sorts and filters'],
  [5, 'Dial', 'clock', 'purple', 'A day on a 24-hour face, with a hand to turn'],
  [5, 'ValueView', 'braces', 'blue', 'Any JSON value as a form, edited in place'],
  [5, 'Diff', 'file-diff', 'rose', 'What changed between two values'],
  [5, 'Treemap', 'layout-dashboard', 'teal', 'Tiles as large as their share'],
  [5, 'Flow', 'waypoints', 'purple', 'Who writes, where, and who listens'],
  [6, 'Video', 'circle-play', 'rose', 'A recording the worker has, played in the page'],
  [10, 'Band', 'square', 'green', "A stretch in the worker's own colour"],
  [10, 'Head', 'app-window', 'green', "A message's first line"],
  [10, 'Places', 'columns-3', 'green', 'One thing in the place it is in'],
  [10, 'Crew', 'users', 'green', 'An i for each check, or each run of a day'],
  [12, 'FileFace', 'image', 'amber', 'What a file looks like, read by the app'],
  [12, 'FileView', 'file-text', 'amber', 'One file, whole, in the app’s own viewer'],
  [12, 'Mosaic', 'layout-dashboard', 'amber', 'Pieces of different sizes that touch'],
  [10, 'Message', 'message-square', 'green', 'What a function did, drawn in the Chat'],
]

const INLINE = {
  Column: ColumnThumb,
  Row: RowThumb,
  Box: BoxThumb,
  Scroll: ScrollThumb,
  Spacer: SpacerThumb,
  Divider: DividerThumb,
  Text: TextThumb,
  Icon: IconThumb,
  Badge: BadgeThumb,
  StatusDot: StatusDotThumb,
  Spinner: SpinnerThumb,
  Progress: ProgressThumb,
  EmptyState: EmptyStateThumb,
  Image: ImageThumb,
  StatusPanel: StatusPanelThumb,
  Markdown: MarkdownThumb,
  Avatar: AvatarThumb,
  Timestamp: TimestampThumb,
  CodeView: CodeViewThumb,
  Button: ButtonThumb,
  IconButton: IconButtonThumb,
  TextField: TextFieldThumb,
  MessageField: MessageFieldThumb,
  Switch: SwitchThumb,
  Segmented: SegmentedThumb,
  Chip: ChipThumb,
  Checkbox: CheckboxThumb,
  List: ListThumb,
  ListRow: ListRowThumb,
  Card: CardThumb,
  Lanes: LanesThumb,
  Stat: StatThumb,
  Chart: ChartThumb,
  Gauge: GaugeThumb,
  Meter: MeterThumb,
  Steps: StepsThumb,
  Waveform: WaveformThumb,
  RemoteScreen: RemoteScreenThumb,
  Widget: WidgetThumb,
  Canvas: CanvasThumb,
  Compare: CompareThumb,
  Blocks: BlocksThumb,
  Pin: PinThumb,
  Ring: RingThumb,
  Road: RoadThumb,
  Tiles: TilesThumb,
  Spine: SpineThumb,
  Timeline: TimelineThumb,
  HeatGrid: HeatGridThumb,
  Sentence: SentenceThumb,
  Slider: SliderThumb,
  Countdown: CountdownThumb,
  HtmlView: HtmlViewThumb,
  ...Object.fromEntries(
    NATIVE_ONLY.map(([catalog, name, icon, hue, caption]) => [
      name,
      () => <NativeOnly name={name} icon={icon} hue={hue} caption={caption} catalog={catalog} />,
    ]),
  ),
  clock: ClockThumb,
}

const PAGES = { Page: PageThumb, ListDetail: ListDetailThumb, Sheet: SheetThumb }

defineApp({
  catalog: 13,
  // Declared so the thumbnails may draw a Widget.
  widgets: {
    machine: defineWidget({ title: 'Machine', icon: 'cpu', sizes: ['S', 'M', 'L'], view: WidgetScene }),
  },
  pages: {
    root: ClockThumb,
    ...Object.fromEntries(Object.entries(INLINE).map(([name, component]) => [`thumb-${name}`, component])),
    ...Object.fromEntries(Object.entries(PAGES).map(([name, component]) => [`thumb-${name}`, component])),
  },
})
