/**
 * This machine (its name, OS, uptime, CPU and kernel: which machine this
 * is, when the mesh has several) and Battery (the charge, its state and
 * time, the battery's health and cycles).
 */
import {
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineWidget,
  For,
  iii,
  on,
  onCleanup,
  Row,
  Show,
  Stat,
  Text,
  untrack,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { type Battery, bytesText, num, pct, span, uptime } from './data'
import { useMachine } from './follow'
import { type Hue, Missing, Ready } from './ui'

// ── This machine ────────────────────────────────────────────────────────────

export const host = defineWidget({
  title: 'This machine',
  icon: 'server',
  blurb: "The machine's name, OS, uptime, CPU and kernel, to tell machines apart",
  sizes: ['M', 'L'],
  view: HostView,
})

function HostView() {
  const w = useWidget<typeof host>()
  // Nothing here moves by the second: the snapshot once, the uptime counted on by the minute.
  const feed = useMachine({ snapshot: true, samples: false, refresh: 3_600 })
  const [minute, setMinute] = createSignal(0)
  createEffect(() => {
    if (!iii.env.visible) return
    const timer = setInterval(() => setMinute((m) => m + 1), 60_000)
    onCleanup(() => clearInterval(timer))
  })
  // The minute count when the snapshot came, so the uptime counts on from it.
  const base = createMemo(on(feed.snapshot, () => untrack(minute)))
  const up = () => {
    const s = feed.snapshot()
    return s ? uptime((num(s.host.uptime_s) ?? 0) + (minute() - base()) * 60) : ''
  }
  const facts = () => {
    const s = feed.snapshot()
    if (!s) return []
    const out: [string, string][] = [
      ['Kernel', s.host.kernel],
      [
        'Memory',
        `${bytesText(s.memory.total)}${s.memory.swap_total ? ` · ${bytesText(s.memory.swap_total)} swap` : ''}`,
      ],
    ]
    const gpus = (s.gpus ?? []).map((g) => g.name).filter(Boolean)
    if (gpus.length) out.push([gpus.length > 1 ? 'GPUs' : 'GPU', gpus.join(' · ')])
    const volumes = (s.volumes ?? []).filter((v) => v && num(v.total) !== null)
    if (volumes.length) {
      const total = volumes.reduce((acc, v) => acc + (num(v.total) ?? 0), 0)
      out.push(['Storage', `${bytesText(total)} in ${volumes.length} volume${volumes.length === 1 ? '' : 's'}`])
    }
    const disks = (s.disks ?? []).map((d) => d?.id).filter((id): id is string => typeof id === 'string')
    if (disks.length) out.push(['Disks', disks.join(' · ')])
    const nets = (s.net ?? []).map((n) => n?.id).filter((id): id is string => typeof id === 'string')
    if (nets.length) out.push(['Network', nets.join(' · ')])
    if (s.host.virtual) out.push(['Runs in', `a ${s.host.virtual}`])
    return out
  }

  return (
    <Widget open="root" testTag="host">
      <Ready tag="host" ready={feed.snapshot() !== null} error={feed.error()}>
        <Show when={feed.snapshot()}>
          {(s) => (
            <Column gap={4} weight={1}>
              <Text testTag="host-name" role="heading" maxLines={1}>
                {s().host.name}
              </Text>
              <Text testTag="host-os" role="small" tone="secondary" maxLines={1}>
                {`${s().host.os} · ${s().host.arch}`}
              </Text>
              <Text testTag="host-uptime" role="small" tone="secondary" maxLines={1}>
                {`Up ${up()}`}
              </Text>
              <Text testTag="host-cpu" role="small" tone="muted" maxLines={1}>
                {`${s().cpu.model} · ${s().cpu.threads} threads`}
              </Text>
              <Column gap={8} visible={w.size() === 'L'} testTag="host-facts" padding={[8, 0, 0, 0]}>
                <For each={facts()}>
                  {([k, v]) => (
                    <Row gap={8}>
                      <Text role="micro" tone="muted" width={64}>
                        {k.toUpperCase()}
                      </Text>
                      <Text role="small" weight={1} maxLines={2}>
                        {v}
                      </Text>
                    </Row>
                  )}
                </For>
              </Column>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Battery ─────────────────────────────────────────────────────────────────

export const battery = defineWidget({
  title: 'Battery',
  icon: 'plug',
  blurb: 'The charge, whether it is charging and for how long, the battery health and cycles',
  sizes: ['S', 'M'],
  view: BatteryView,
})

/** `charging · full in 52 min` (`full in 52 min` when `short`), `3 h 10 min left`, `full`. */
export function batteryState(b: Battery | null | undefined, short = false): string {
  if (!b) return ''
  const t = num(b.time_s)
  switch (b.state) {
    case 'charging':
      return t ? `${short ? '' : 'charging · '}full in ${span(t)}` : 'charging'
    case 'discharging':
      return t ? `${span(t)} left` : 'on battery'
    case 'full':
      return 'full'
    default:
      return ''
  }
}

function BatteryView() {
  const w = useWidget<typeof battery>()
  const feed = useMachine({ series: () => ['battery'], window: () => '1h', snapshot: true, refresh: 30 })
  const b = () => feed.snapshot()?.battery ?? null
  const charge = () => feed.now('battery') ?? num(b()?.pct)
  const draining = () => b()?.state === 'discharging'
  const low = () => draining() && (charge() ?? 100) <= 20
  const hue = (): Hue =>
    !draining() ? 'green' : (charge() ?? 100) <= 10 ? 'rose' : (charge() ?? 100) <= 20 ? 'amber' : 'green'
  const absent = () => feed.snapshot() !== null && !b() && charge() === null

  return (
    <Widget tone={low() ? ((charge() ?? 100) <= 10 ? 'danger' : 'attention') : 'default'} open="root" testTag="battery">
      <Ready tag="battery" ready={feed.any()} error={feed.error()}>
        <Show
          when={!absent()}
          fallback={<Missing tag="battery" icon="plug" title="No battery" text="This machine runs on mains power." />}
        >
          <Row gap={12} weight={1} align="stretch">
            <Stat
              testTag="battery-charge"
              weight={1}
              label="Charge"
              value={pct(charge())}
              unit="%"
              hue={hue()}
              detail={batteryState(b(), w.size() === 'S') || undefined}
              series={feed.points('battery')}
              chart="backdrop"
            />
            <Column gap={10} width={96} justify="center" visible={w.size() === 'M'} testTag="battery-health">
              <Column gap={2}>
                <Text role="micro" tone="muted">
                  HEALTH
                </Text>
                <Text testTag="battery-health-pct" role="strong">
                  {num(b()?.health_pct) === null ? '–' : `${pct(b()?.health_pct)}%`}
                </Text>
              </Column>
              <Column gap={2}>
                <Text role="micro" tone="muted">
                  CYCLES
                </Text>
                <Text testTag="battery-cycles" role="strong">
                  {num(b()?.cycles) === null ? '–' : String(b()?.cycles)}
                </Text>
              </Column>
            </Column>
          </Row>
        </Show>
      </Ready>
    </Widget>
  )
}
