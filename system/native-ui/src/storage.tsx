/**
 * Volumes (how full each volume is), SSD health (each NVMe drive's wear,
 * writes, errors, hours and temperature) and Traffic (network or disk
 * traffic mirrored: in above the line, out below it).
 */
import {
  Chart,
  Column,
  createEffect,
  createList,
  defineWidget,
  List,
  Meter,
  param,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import {
  agoLabels,
  bytesText,
  clock,
  type History,
  joined,
  niceCeil,
  num,
  pct,
  pointTime,
  rate,
  rateText,
  type Ssd,
  summary,
} from './data'
import { useMachine } from './follow'
import { Missing, Ready } from './ui'

const levelOf = (share: number, warn: number, danger: number): 0 | 1 | 2 =>
  share >= danger ? 2 : share >= warn ? 1 : 0
const BAR_HUES = ['blue', 'amber', 'rose'] as const

// ── Volumes ─────────────────────────────────────────────────────────────────

export const volumes = defineWidget({
  title: 'Volumes',
  icon: 'database',
  blurb: 'How full each volume is, live',
  sizes: ['M', 'L'],
  view: VolumesView,
})

interface VolumeItem {
  key: string
  mount: string
  text: string
  values: number[]
  hues: string[]
}

function VolumesView() {
  const feed = useMachine({ snapshot: true, refresh: 300 })
  const list = () =>
    (feed.snapshot()?.volumes ?? []).filter((v) => v && typeof v.mount === 'string' && num(v.total) !== null)
  const shares = () =>
    list().map((v, i) => {
      const live = num(feed.values()[`space:${v.mount}`])
      const share = live ?? (v.total > 0 ? (v.used / v.total) * 100 : 0)
      return { v, i, share, used: live !== null ? (live / 100) * v.total : v.used, level: levelOf(share, 75, 90) }
    })
  const rows = createList<VolumeItem>({ key: 'key' })
  createEffect(() =>
    rows.set(
      shares()
        // The fullest first, so a cut list keeps them.
        .sort((a, b) => b.level - a.level || a.i - b.i)
        .map(({ v, share, used, level }) => ({
          key: v.mount,
          mount: v.mount,
          text: `${pct(share)}% · ${bytesText(used)} of ${bytesText(v.total)}`,
          values: [Math.max(0, Math.min(100, share))],
          hues: [BAR_HUES[level]],
        })),
    ),
  )
  const full = () => shares().filter((s) => s.level === 2).length

  return (
    <Widget
      subtitle={list().length ? `${list().length} volume${list().length === 1 ? '' : 's'}` : undefined}
      badge={full() ? `${full()} full` : undefined}
      tone={full() ? 'attention' : 'default'}
      open="root"
      testTag="volumes"
    >
      <Ready tag="volumes" ready={feed.snapshot() !== null} error={feed.error()}>
        <Show
          when={list().length > 0}
          fallback={
            <Missing tag="volumes" icon="database" title="No volumes" text="The worker finds no volume it can read." />
          }
        >
          <List
            testTag="volumes-list"
            source={rows}
            fit
            weight={1}
            gap={8}
            templates={[
              (row) => (
                <Column gap={4}>
                  <Row gap={8}>
                    <Text role="smallStrong" weight={1} maxLines={1}>
                      {row.mount}
                    </Text>
                    <Text role="small" tone="secondary">
                      {row.text}
                    </Text>
                  </Row>
                  <Meter values={row.values} max={100} hues={row.hues} thickness={8} />
                </Column>
              ),
            ]}
          />
        </Show>
      </Ready>
    </Widget>
  )
}

// ── SSD health ──────────────────────────────────────────────────────────────

export const ssd = defineWidget({
  title: 'SSD health',
  icon: 'hard-drive',
  blurb: "Each NVMe drive's wear, data written, errors, hours on and temperature",
  sizes: ['M', 'L'],
  view: SsdView,
})

interface DriveItem {
  key: string
  model: string
  temp: string
  values: number[]
  hues: string[]
  line: string
}

type Drive = Extract<Ssd, { error?: undefined }>

/** `3% worn · 41 TB written · no errors · 8213 h on`. */
export function driveLine(d: Drive): string {
  const parts: string[] = []
  if (num(d.wear_pct) !== null) parts.push(`${pct(d.wear_pct)}% worn`)
  if (num(d.written_bytes) !== null) parts.push(`${bytesText(d.written_bytes as number)} written`)
  const e = num(d.errors)
  if (e !== null) parts.push(e === 0 ? 'no errors' : `${e} error${e === 1 ? '' : 's'}`)
  if (num(d.power_on_h) !== null) parts.push(`${Math.round(d.power_on_h as number)} h on`)
  return parts.join(' · ')
}

const PERMISSION =
  'The worker reads NVMe health with an admin command: on Linux, run it as root or give it CAP_SYS_ADMIN.'

function SsdView() {
  const feed = useMachine({ snapshot: true, samples: false, refresh: 300 })
  const drives = () => (feed.snapshot()?.ssd ?? []).filter((d) => d && typeof d.id === 'string')
  const ok = () => drives().filter((d): d is Drive => !d.error)
  const denied = () => drives().filter((d) => d.error === 'permission')
  const unsupported = () => drives().filter((d) => d.error === 'unsupported')
  const rows = createList<DriveItem>({ key: 'key' })
  createEffect(() =>
    rows.set(
      ok().map((d) => {
        const wear = num(d.wear_pct) ?? 0
        return {
          key: d.id,
          model: d.model || d.id,
          temp: num(d.c) === null ? '' : joined([pct(d.c), '°C']),
          values: [Math.max(0, Math.min(100, wear))],
          hues: [BAR_HUES[levelOf(wear, 80, 95)]],
          line: driveLine(d),
        }
      }),
    ),
  )
  const others = () =>
    [
      ...denied().map((d) => `${d.model || d.id}: needs root or CAP_SYS_ADMIN`),
      ...unsupported().map((d) => `${d.model || d.id}: reports no health`),
    ].join(' · ')
  const worn = () => ok().some((d) => (num(d.wear_pct) ?? 0) >= 90 || (num(d.errors) ?? 0) > 0)

  return (
    <Widget
      subtitle={ok().length > 1 ? `${ok().length} drives` : undefined}
      tone={worn() ? 'attention' : 'default'}
      open="root"
      testTag="ssd"
    >
      <Ready tag="ssd" ready={feed.snapshot() !== null} error={feed.error()}>
        <Show
          when={ok().length > 0}
          fallback={
            <Show
              when={denied().length === 0}
              fallback={<Missing tag="ssd" icon="lock" title="Drive health needs permission" text={PERMISSION} />}
            >
              <Show
                when={unsupported().length === 0}
                fallback={
                  <Missing
                    tag="ssd"
                    icon="hard-drive"
                    title="No drive health here"
                    text="These drives don't report their health to the worker: only NVMe drives do."
                  />
                }
              >
                <Missing
                  tag="ssd"
                  icon="hard-drive"
                  title="No NVMe drives"
                  text="The worker finds no NVMe drive on this machine."
                />
              </Show>
            </Show>
          }
        >
          <List
            testTag="ssd-list"
            source={rows}
            fit
            weight={1}
            gap={10}
            templates={[
              (row) => (
                <Column gap={4}>
                  <Row gap={8}>
                    <Text role="smallStrong" weight={1} maxLines={1}>
                      {row.model}
                    </Text>
                    <Text role="small" tone="secondary">
                      {row.temp}
                    </Text>
                  </Row>
                  <Meter values={row.values} max={100} hues={row.hues} thickness={6} />
                  <Text role="small" tone="muted" maxLines={1}>
                    {row.line}
                  </Text>
                </Column>
              ),
            ]}
          />
          <Text testTag="ssd-others" role="micro" tone="muted" maxLines={2} visible={others() !== ''}>
            {others()}
          </Text>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Traffic ─────────────────────────────────────────────────────────────────

export const traffic = defineWidget({
  title: 'Traffic',
  icon: 'arrow-down-up',
  blurb: 'Network or disk traffic mirrored: in above the line, out below it',
  sizes: ['M', 'L', 'XL'],
  params: {
    source: param.one(
      [
        { value: 'network', label: 'Network' },
        { value: 'disk', label: 'Disk' },
      ],
      { label: 'Source', default: 'network' },
    ),
    interface: param.from('system::interfaces', { label: 'Interface', when: { source: 'network' } }),
    disk: param.from('system::disks', { label: 'Disk', when: { source: 'disk' } }),
  },
  view: TrafficView,
})

/** The divisor and unit that show rates up to `n` B/s as numbers under 1000. */
export function rateScale(n: number): [number, string] {
  const [, unit] = rate(n)
  const div = { 'B/s': 1, 'kB/s': 1e3, 'MB/s': 1e6, 'GB/s': 1e9, 'TB/s': 1e12, 'PB/s': 1e15 }[unit] ?? 1
  return [div, unit]
}

function TrafficView() {
  const w = useWidget<typeof traffic>()
  const net = () => w.params().source !== 'disk'
  const device = () => (net() ? w.params().interface : w.params().disk)
  const keys = () => {
    const sfx = device() ? `:${device()}` : ''
    return net() ? [`net.rx${sfx}`, `net.tx${sfx}`] : [`disk.read${sfx}`, `disk.write${sfx}`]
  }
  const feed = useMachine({ series: () => keys() })
  const names = () => (net() ? ['in', 'out'] : ['read', 'write'])
  const pIn = () => feed.points(keys()[0])
  const pOut = () => feed.points(keys()[1])
  const nowIn = () => feed.now(keys()[0])
  const nowOut = () => feed.now(keys()[1])
  const sIn = () => summary(pIn())
  const sOut = () => summary(pOut())
  const scale = () => rateScale(Math.max(1, sIn().peak ?? 0, sOut().peak ?? 0, nowIn() ?? 0, nowOut() ?? 0))
  // One scale for both sides, each side as tall as its own peak needs (at least 15 % of the other's): the
  // line sits where the two meet, and a quiet upload does not leave half the chart empty.
  const bounds = () => {
    const u = scale()[0]
    const up = Math.max(sIn().peak ?? 0, nowIn() ?? 0) / u
    const down = Math.max(sOut().peak ?? 0, nowOut() ?? 0) / u
    const least = 0.15 * Math.max(up, down, 1 / u)
    return { max: niceCeil(Math.max(up, least)), min: -niceCeil(Math.max(down, least)) }
  }
  const scaled = (p: (number | null)[], sign: number) => p.map((v) => (v === null ? null : (sign * v) / scale()[0]))
  const legend = () => [`↓ ${names()[0]} ${rateText(nowIn() ?? 0)}`, `↑ ${names()[1]} ${rateText(nowOut() ?? 0)}`]
  const step = () => feed.history()?.step_s ?? 0
  const total = (p: (number | null)[]) => p.reduce<number>((acc, v) => acc + (v ?? 0), 0) * step()
  const peakAt = (p: (number | null)[], s: ReturnType<typeof summary>) => {
    const h = feed.history()
    return h && s.peak !== null ? `${rateText(s.peak)} at ${clock(pointTime(h, s.at, p.length))}` : '–'
  }
  const windowText = () => {
    const n = pIn().length * step()
    return n >= 3_600 ? `${Math.round(n / 3_600)} h` : `${Math.round(n / 60)} min`
  }
  const totals = () =>
    `${bytesText(total(pIn()))} ${names()[0]} · ${bytesText(total(pOut()))} ${names()[1]} over ${windowText()}`
  const missing = () => feed.history() !== null && !feed.reports(keys()[0]) && !feed.reports(keys()[1])

  const chart = () => (
    <Chart
      testTag="traffic-chart"
      weight={1}
      kind="area"
      series={[scaled(pIn(), 1), scaled(pOut(), -1)]}
      hues={['blue', 'purple']}
      legend={legend()}
      min={bounds().min}
      max={bounds().max}
      unit={scale()[1]}
      thresholds={[{ value: 0 }]}
      axes={w.size() === 'XL'}
      labels={w.size() === 'XL' && feed.history() ? agoLabels(feed.history() as History, pIn().length) : undefined}
      height={-1}
    />
  )
  const side = (i: 0 | 1) => {
    const p = i === 0 ? pIn() : pOut()
    const s = i === 0 ? sIn() : sOut()
    const v = i === 0 ? nowIn() : nowOut()
    const [value, unit] = v === null ? ['–', 'B/s'] : rate(v)
    return (
      <Stat
        testTag={`traffic-${names()[i]}`}
        weight={1}
        label={`${i === 0 ? '↓' : '↑'} ${names()[i][0].toUpperCase()}${names()[i].slice(1)}`}
        value={value}
        unit={unit}
        hue={i === 0 ? 'blue' : 'purple'}
        detail={`peak ${peakAt(p, s)}`}
      />
    )
  }

  return (
    <Widget subtitle={device() || (net() ? 'All interfaces' : 'All disks')} open="root" testTag="traffic">
      <Ready tag="traffic" ready={feed.any()} error={feed.error()}>
        <Show
          when={!missing()}
          fallback={
            <Missing
              tag="traffic"
              icon="arrow-down-up"
              title="Nothing to show"
              text={`This machine reports no traffic for ${device() || (net() ? 'its interfaces' : 'its disks')}.`}
            />
          }
        >
          <Show
            when={w.size() === 'XL'}
            fallback={
              <Column gap={6} weight={1}>
                {chart()}
                <Column gap={2} visible={w.size() === 'L'} testTag="traffic-detail">
                  <Text role="small" tone="muted" maxLines={1}>
                    {`Peak ↓ ${peakAt(pIn(), sIn())} · ↑ ${peakAt(pOut(), sOut())}`}
                  </Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {totals()}
                  </Text>
                </Column>
              </Column>
            }
          >
            <Row gap={12} weight={1} align="stretch">
              {chart()}
              <Column gap={8} width={230} testTag="traffic-detail">
                {side(0)}
                {side(1)}
                <Text testTag="traffic-total" role="small" tone="muted" maxLines={2}>
                  {totals()}
                </Text>
              </Column>
            </Row>
          </Show>
        </Show>
      </Ready>
    </Widget>
  )
}
