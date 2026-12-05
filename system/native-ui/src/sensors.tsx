/**
 * Temperatures (every sensor of the snapshot, tinted by how close it is to
 * its own limit, with its history at L and XL) and Fans (each fan's speed;
 * a GPU stops its fans at idle, so a stopped fan reads "stopped"). The
 * sensors come from `system::snapshot`, their live values from
 * `system::on-sample` (`temp:<id>`, `fan:<id>`). Each is a List that fits
 * the cell and ends with "+N more".
 */
import {
  Badge,
  Chart,
  Column,
  createEffect,
  createList,
  defineWidget,
  Icon,
  List,
  Meter,
  Row,
  Show,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { joined, num, type Points, pct, type Snapshot, tempLimits } from './data'
import { useMachine } from './follow'
import { Missing, Ready, rowHeight } from './ui'

type Level = 0 | 1 | 2

// ── Temperatures ────────────────────────────────────────────────────────────

export const temps = defineWidget({
  title: 'Temperatures',
  icon: 'thermometer',
  blurb: 'Every temperature sensor, tinted by how close it is to its own limit',
  sizes: ['M', 'L', 'XL'],
  view: TempsView,
})

interface SensorItem {
  key: string
  /** 0: a bar (M); 1: a sparkline (L, XL). */
  kind: 0 | 1
  label: string
  value: string
  values: number[]
  max: number
  hues: string[]
  variant: 'default' | 'warn' | 'alert'
  limit: string
  wide: boolean
  points: Points
  /** The sparkline's range: the window's lowest and highest, at least 6 °C apart. */
  lo: number
  hi: number
  /** The sparkline's height: the rows share the cell's height. */
  h: number
}

/** A range around `points` at least `least` wide, to see a trend without inventing one. */
function spanOf(points: Points, least: number): { lo: number; hi: number } {
  const known = points.filter((v): v is number => v !== null)
  if (!known.length) return { lo: 0, hi: least }
  let lo = Math.floor(Math.min(...known))
  let hi = Math.ceil(Math.max(...known))
  const pad = Math.max(1, Math.ceil((least - (hi - lo)) / 2))
  lo -= pad
  hi += pad
  return { lo: Math.max(0, lo), hi }
}

const withSpan = (points: Points, least: number) => ({ points, ...spanOf(points, least) })

const TEMP_HUES = ['teal', 'amber', 'rose'] as const
const VARIANTS = ['default', 'warn', 'alert'] as const

function TempsView() {
  const w = useWidget<typeof temps>()
  const charted = () => w.size() !== 'M'
  const sensors = (s: Snapshot | null) => (s?.temps ?? []).filter((t) => t && typeof t.id === 'string')
  const feed = useMachine({
    series: (f) => (charted() && f.snapshot() ? sensors(f.snapshot()).map((t) => `temp:${t.id}`) : null),
    snapshot: true,
    refresh: 60,
  })
  const rows = createList<SensorItem>({ key: 'key', kind: 'kind' })
  const levels = () =>
    sensors(feed.snapshot()).map((t, i) => {
      const c = feed.now(`temp:${t.id}`) ?? num(t.c)
      const lim = tempLimits(t.max)
      const level: Level = c === null ? 0 : c >= lim.danger ? 2 : c >= lim.warn ? 1 : 0
      return { t, i, c, lim, level }
    })
  createEffect(() => {
    const h = rowHeight(w.box(), w.size(), levels().length, 4)
    const all = levels()
      // The ones near their limit first, so a cut list keeps them.
      .sort((a, b) => b.level - a.level || a.i - b.i)
      .map(
        ({ t, c, lim, level }): SensorItem => ({
          key: t.id,
          kind: charted() ? 1 : 0,
          label: t.label || t.id,
          value: joined([pct(c), '°C']),
          values: [Math.max(0, c ?? 0)],
          max: lim.top,
          hues: [TEMP_HUES[level]],
          variant: VARIANTS[level],
          limit: typeof t.max === 'number' ? `max ${Math.round(t.max)} °C` : '',
          wide: w.size() === 'XL',
          ...withSpan(charted() ? feed.points(`temp:${t.id}`) : [], 6),
          h,
        }),
      )
    rows.set(all)
  })
  const worst = () => Math.max(0, ...levels().map((l) => l.level))

  return (
    <Widget
      subtitle={sensors(feed.snapshot()).length ? `${sensors(feed.snapshot()).length} sensors` : undefined}
      tone={worst() === 2 ? 'danger' : worst() === 1 ? 'attention' : 'default'}
      open="root"
      testTag="temps"
    >
      <Ready tag="temps" ready={feed.snapshot() !== null} error={feed.error()}>
        <Show
          when={sensors(feed.snapshot()).length > 0}
          fallback={
            <Missing
              tag="temps"
              icon="thermometer"
              title="No temperature sensors"
              text="The worker finds no sensor it can read on this machine."
            />
          }
        >
          <List
            testTag="temps-list"
            source={rows}
            fit
            weight={1}
            gap={w.size() === 'M' ? 6 : 4}
            templates={[
              (row) => (
                <Column gap={3}>
                  <Row gap={8}>
                    <Text role="small" weight={1} maxLines={1}>
                      {row.label}
                    </Text>
                    <Text role="smallStrong">{row.value}</Text>
                  </Row>
                  <Meter values={row.values} max={row.max} hues={row.hues} thickness={6} />
                </Column>
              ),
              (row) => (
                <Row gap={10} align="center">
                  <Text role="small" width={132} maxLines={1}>
                    {row.label}
                  </Text>
                  <Chart
                    kind="area"
                    weight={1}
                    height={row.h}
                    series={row.points}
                    hues={row.hues}
                    min={row.lo}
                    max={row.hi}
                  />
                  <Text role="micro" tone="muted" width={88} align="end" visible={row.wide}>
                    {row.limit}
                  </Text>
                  <Badge variant={row.variant}>{row.value}</Badge>
                </Row>
              ),
            ]}
          />
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Fans ────────────────────────────────────────────────────────────────────

export const fans = defineWidget({
  title: 'Fans',
  icon: 'fan',
  blurb: "Each fan's speed, live; a GPU stops its fans when it idles",
  sizes: ['M', 'L'],
  view: FansView,
})

interface FanItem {
  key: string
  kind: 0 | 1
  label: string
  value: string
  tone: 'default' | 'muted'
  points: Points
  lo: number
  hi: number
  h: number
}

/** `1240 RPM`, `stopped`. */
export const rpmText = (n: number | null) => (n === null ? '–' : n < 1 ? 'stopped' : `${Math.round(n)} RPM`)

function FansView() {
  const w = useWidget<typeof fans>()
  const list = () => (feed.snapshot()?.fans ?? []).filter((f) => f && typeof f.id === 'string')
  const feed = useMachine({
    series: (f) =>
      w.size() === 'L' && f.snapshot()
        ? (f.snapshot()?.fans ?? []).filter((x) => x && typeof x.id === 'string').map((x) => `fan:${x.id}`)
        : null,
    snapshot: true,
    refresh: 60,
  })
  const speed = (id: string, rpm: number | null) => feed.now(`fan:${id}`) ?? num(rpm)
  const rows = createList<FanItem>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    // L: the name and speed over a sparkline as wide as the cell, the rows sharing its height.
    const h = rowHeight(w.box(), w.size(), list().length, 10, 96) - 22
    rows.set(
      list().map((f) => {
        const v = speed(f.id, f.rpm)
        return {
          key: f.id,
          kind: w.size() === 'L' ? 1 : 0,
          label: f.label || f.id,
          value: rpmText(v),
          tone: v !== null && v < 1 ? 'muted' : 'default',
          ...withSpan(w.size() === 'L' ? feed.points(`fan:${f.id}`) : [], 200),
          h,
        }
      }),
    )
  })
  const spinning = () => list().filter((f) => (speed(f.id, f.rpm) ?? 0) >= 1).length

  return (
    <Widget
      subtitle={list().length ? `${spinning()} of ${list().length} spinning` : undefined}
      open="root"
      testTag="fans"
    >
      <Ready tag="fans" ready={feed.snapshot() !== null} error={feed.error()}>
        <Show
          when={list().length > 0}
          fallback={
            <Missing tag="fans" icon="fan" title="No fans" text="The worker finds no fan sensor on this machine." />
          }
        >
          <List
            testTag="fans-list"
            source={rows}
            fit
            weight={1}
            gap={w.size() === 'L' ? 10 : 6}
            templates={[
              (row) => (
                <Row gap={8} align="center">
                  <Icon name="fan" size={14} />
                  <Text role="small" weight={1} maxLines={1}>
                    {row.label}
                  </Text>
                  <Text role="smallStrong" tone={row.tone}>
                    {row.value}
                  </Text>
                </Row>
              ),
              (row) => (
                <Column gap={4}>
                  <Row gap={8} align="center">
                    <Icon name="fan" size={14} />
                    <Text role="small" weight={1} maxLines={1}>
                      {row.label}
                    </Text>
                    <Text role="smallStrong" tone={row.tone}>
                      {row.value}
                    </Text>
                  </Row>
                  <Chart kind="area" height={row.h} series={row.points} hues={['teal']} min={row.lo} max={row.hi} />
                </Column>
              ),
            ]}
          />
        </Show>
      </Ready>
    </Widget>
  )
}
