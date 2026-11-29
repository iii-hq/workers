/**
 * Load (the 1, 5 and 15 minute load against the thread count), Cores
 * (each logical CPU as a cell of a heat map) and Pressure (how often tasks
 * wait for the CPU, memory or I/O: Linux PSI).
 *
 * The heat map is a grid of Meters, one per logical CPU: the catalogue has
 * no coloured cell, and a Meter is the one node with both a fill and a hue,
 * so each cell shows its load twice, as length and as colour (blue, amber
 * from 60 %, rose from 85 %). When the CPUs are too many for cells of a
 * legible size, it is one bar Chart instead (one bar per CPU, the 85 %
 * line).
 */
import {
  Chart,
  Column,
  createMemo,
  defineWidget,
  For,
  Meter,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { clock, heat, joined, num, pct, pct1, pointTime, sameList, summary } from './data'
import { useMachine } from './follow'
import { body, type Hue, inRows, Missing, Ready, type Tile, Tiles } from './ui'

// ── Load ────────────────────────────────────────────────────────────────────

export const load = defineWidget({
  title: 'Load',
  icon: 'gauge',
  blurb: 'The 1, 5 and 15 minute load against the number of CPU threads',
  sizes: ['S', 'M'],
  view: LoadView,
})

const loadText = (n: number | null | undefined) => (typeof n === 'number' ? n.toFixed(2) : '–')

function LoadView() {
  const w = useWidget<typeof load>()
  const feed = useMachine({ series: () => ['load'], snapshot: true, refresh: 60 })
  const threads = () => num(feed.snapshot()?.cpu.threads) ?? null
  const avg = (i: number) => num(feed.snapshot()?.cpu.load?.[i])
  const one = () => feed.now('load') ?? avg(0)
  const share = () => {
    const t = threads()
    const v = one()
    return t && v !== null ? v / t : null
  }
  // Purple as on Machine; amber from 70 % of the threads, rose once they are all busy.
  const hue = (): Hue => {
    const s = share()
    return s === null || s < 0.7 ? 'purple' : s >= 1 ? 'rose' : 'amber'
  }
  const sentence = () =>
    one() !== null && threads() ? `${loadText(one())} of ${threads()} threads busy over the last minute` : ''

  return (
    <Widget tone={(share() ?? 0) >= 1 ? 'attention' : 'default'} open="root" testTag="load">
      <Ready tag="load" ready={feed.any()} error={feed.error()}>
        <Show
          when={w.size() === 'M'}
          fallback={
            <Column weight={1}>
              <Stat
                testTag="load-1"
                weight={1}
                label="1 min"
                value={loadText(one())}
                detail={threads() ? `of ${threads()} threads` : undefined}
                hue={hue()}
                series={feed.points('load')}
                chart="backdrop"
              />
            </Column>
          }
        >
          <Column gap={6} weight={1}>
            <Row gap={8} weight={1} align="stretch">
              <Stat
                testTag="load-1"
                weight={1}
                label="1 min"
                value={loadText(one())}
                hue={hue()}
                series={feed.points('load')}
                chart="backdrop"
              />
              <Stat testTag="load-5" weight={1} label="5 min" value={loadText(avg(1))} hue="purple" />
              <Stat testTag="load-15" weight={1} label="15 min" value={loadText(avg(2))} hue="purple" />
            </Row>
            <Text testTag="load-sentence" role="small" tone="muted" maxLines={1} visible={sentence() !== ''}>
              {sentence()}
            </Text>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Cores ───────────────────────────────────────────────────────────────────

export const cores = defineWidget({
  title: 'Cores',
  icon: 'layout-grid',
  blurb: 'Each logical CPU as a cell of a heat map, coloured by how busy it is',
  sizes: ['M', 'L', 'XL'],
  view: CoresView,
})

/** A cell is a bar at least this wide and this thick, about three times as wide as thick, at most 32 thick. */
const CELL = { w: 24, h: 6, gap: 4, thickest: 32 }

/**
 * The columns and the bar thickness that give `n` cells the most room in `box`, or null when they don't fit.
 * A last row left half empty counts against a choice (fill squared), so 16 cells go 4 × 4 or 2 × 8, not 3 × 6.
 */
export function coreGrid(n: number, box: { w: number; h: number }): { cols: number; thickness: number } | null {
  let best: { cols: number; thickness: number; score: number } | null = null
  for (let cols = 1; cols <= n; cols++) {
    const rows = Math.ceil(n / cols)
    const cw = (box.w - CELL.gap * (cols - 1)) / cols
    const ch = (box.h - CELL.gap * (rows - 1)) / rows
    if (cw < CELL.w || ch < CELL.h) continue
    const fill = n / (rows * cols)
    const score = Math.min(cw / 3, ch) * fill * fill
    if (!best || score > best.score) best = { cols, thickness: Math.floor(Math.min(CELL.thickest, ch, cw / 3)), score }
  }
  return best && { cols: best.cols, thickness: Math.max(CELL.h, best.thickness) }
}

/** `16 threads · one pinned at 100%`, `· 3 above 85%`, `· the busiest at 37%`. */
export function coresDetail(loads: readonly (number | null)[]): string {
  const n = loads.length
  const known = loads.filter((v): v is number => v !== null)
  const pinned = known.filter((v) => v >= 99).length
  const hot = known.filter((v) => v >= 85).length
  const head = `${n} thread${n === 1 ? '' : 's'}`
  if (pinned) return `${head} · ${pinned === 1 ? 'one' : pinned} pinned at 100%`
  if (hot) return `${head} · ${hot} above 85%`
  if (!known.length) return head
  return `${head} · the busiest at ${pct(Math.max(...known))}%`
}

function CoresView() {
  const w = useWidget<typeof cores>()
  const feed = useMachine({ snapshot: true })
  const count = () => {
    const s = feed.snapshot()
    const n = s?.cpu.cores?.length || s?.cpu.threads || 0
    if (n) return n
    let m = 0
    for (const k of Object.keys(feed.values())) if (/^cpu:\d+$/.test(k)) m++
    return m
  }
  const loadOf = (i: number): number | null => {
    const v = feed.values()[`cpu:${i}`]
    return typeof v === 'number' ? v : num(feed.snapshot()?.cpu.cores?.[i])
  }
  const indices = createMemo(() => Array.from({ length: count() }, (_, i) => i), [], sameList)
  const loads = () => indices().map(loadOf)
  // The grid takes the body less the detail line under it.
  const grid = createMemo(() => {
    const b = body(w.box(), w.size())
    return coreGrid(count(), { w: b.w, h: b.h - 24 })
  })
  const cols = () => grid()?.cols ?? 1

  return (
    <Widget
      badge={count() ? `${pct(feed.now('cpu'))}%` : undefined}
      tone={(feed.now('cpu') ?? 0) >= 85 ? 'attention' : 'default'}
      open="root"
      testTag="cores"
    >
      <Ready tag="cores" ready={feed.any()} error={feed.error()}>
        <Show
          when={count() > 0}
          fallback={
            <Missing
              tag="cores"
              icon="layout-grid"
              title="No per-CPU figures"
              text="The worker doesn't report each CPU on this machine."
            />
          }
        >
          <Column gap={8} weight={1}>
            <Show
              when={grid()}
              fallback={
                <Chart
                  testTag="cores-chart"
                  weight={1}
                  kind="bar"
                  series={loads()}
                  hues={['blue']}
                  min={0}
                  max={100}
                  unit="%"
                  labels={indices().map((i) => `CPU ${i}`)}
                  thresholds={[{ value: 85, tone: 'warning' }]}
                  height={-1}
                />
              }
            >
              <Column gap={CELL.gap} weight={1} justify="center" testTag="cores-grid">
                <For each={inRows(indices(), cols())}>
                  {(row) => (
                    <Row gap={CELL.gap}>
                      <For each={row}>
                        {(i) => (
                          <Meter
                            testTag={`cores-${i}`}
                            weight={1}
                            values={[Math.max(0, Math.min(100, loadOf(i) ?? 0))]}
                            max={100}
                            hues={[heat(loadOf(i), 60, 85)]}
                            labels={[`CPU ${i}`]}
                            thickness={grid()?.thickness ?? 8}
                          />
                        )}
                      </For>
                      <For each={Array.from({ length: cols() - row.length })}>{() => <Column weight={1} />}</For>
                    </Row>
                  )}
                </For>
              </Column>
            </Show>
            <Text testTag="cores-detail" role="small" tone="muted" maxLines={1}>
              {coresDetail(loads())}
            </Text>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Pressure ────────────────────────────────────────────────────────────────

export const pressure = defineWidget({
  title: 'Pressure',
  icon: 'hourglass',
  blurb: 'How much of the time tasks wait for the CPU, memory or I/O (Linux PSI)',
  sizes: ['S', 'M', 'L'],
  view: PressureView,
})

const PSI: { key: string; label: string; hue: Hue }[] = [
  { key: 'cpu', label: 'CPU', hue: 'blue' },
  { key: 'mem', label: 'Memory', hue: 'purple' },
  { key: 'io', label: 'I/O', hue: 'teal' },
]

function PressureView() {
  const w = useWidget<typeof pressure>()
  const feed = useMachine({ series: () => PSI.map((p) => `psi.${p.key}`) })
  const present = createMemo(() => PSI.filter((p) => feed.reports(`psi.${p.key}`)).map((p) => p.key), [], sameList)
  const value = (k: string) => feed.now(`psi.${k}`)
  const worst = () => {
    let best: string | null = null
    for (const k of present()) if (best === null || (value(k) ?? -1) > (value(best) ?? -1)) best = k
    return best
  }
  const keys = createMemo(() => (w.size() === 'S' ? (worst() ? [worst() as string] : []) : present()), [], sameList)
  const tile = (k: string): Tile => {
    const p = PSI.find((x) => x.key === k) as (typeof PSI)[number]
    const v = value(k)
    const h = feed.history()
    const pts = feed.points(`psi.${k}`)
    const s = summary(pts)
    return {
      key: k,
      label: p.label,
      value: [pct1(v), '%'],
      hue: v !== null && v >= 10 ? heat(v, 10, 25) : p.hue,
      detail:
        w.size() === 'L' && h && s.peak !== null
          ? `peak ${joined([pct1(s.peak), '%'])} at ${clock(pointTime(h, s.at, pts.length))}`
          : undefined,
      series: pts,
    }
  }
  const high = () => (value(worst() ?? '') ?? 0) >= 25

  return (
    <Widget
      subtitle={w.size() === 'S' ? 'Tasks waiting' : 'Time some task waited, last minute'}
      tone={high() ? 'attention' : 'default'}
      open="root"
      testTag="pressure"
    >
      <Ready tag="pressure" ready={feed.any()} error={feed.error()}>
        <Show
          when={present().length > 0}
          fallback={
            <Missing
              tag="pressure"
              icon="hourglass"
              title="No pressure figures"
              text="Linux reports them (PSI) from kernel 4.20; this machine doesn't."
            />
          }
        >
          <Column gap={8} weight={1} testTag="pressure-stats">
            <Tiles tag="pressure" keys={keys()} tile={tile} per={w.size() === 'L' ? 1 : 3} />
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
