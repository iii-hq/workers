/**
 * Health: calm while all is well ("All normal", and what it checks), and
 * a warning when something stays past its limit for a while (the rules are
 * src/rules.ts). It reads the snapshot (the sensors' limits, the volumes),
 * 15 minutes of the figures it judges, and follows the samples.
 */
import {
  Column,
  createMemo,
  defineWidget,
  For,
  Icon,
  Row,
  Show,
  StatusDot,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { useMachine } from './follow'
import { checkHealth, headline } from './rules'
import { Ready } from './ui'

export const health = defineWidget({
  title: 'Health',
  icon: 'shield-check',
  blurb: 'All normal, or what has stayed past its limit: CPU, memory, temperature and space',
  sizes: ['S', 'M'],
  view: HealthView,
})

const DOTS = { ok: 'ok', warning: 'warn', danger: 'alert' } as const
const CHECKS = ['cpu', 'ram', 'temp', 'space'] as const

function HealthView() {
  const w = useWidget<typeof health>()
  const feed = useMachine({
    // What the rules judge, once the snapshot names the sensors and the volumes.
    series: (f) => {
      const s = f.snapshot()
      if (!s && !f.error()) return null
      return [
        'cpu',
        'ram',
        // How a Mac's memory is judged.
        'psi.mem',
        ...(s?.temps ?? []).filter((t) => t && typeof t.id === 'string').map((t) => `temp:${t.id}`),
        ...(s?.volumes ?? []).filter((v) => v && typeof v.mount === 'string').map((v) => `space:${v.mount}`),
      ]
    },
    snapshot: true,
    refresh: 300,
  })
  const result = createMemo(() =>
    checkHealth({
      mac: feed.snapshot()?.host?.kernel?.startsWith('Darwin') ?? false,
      step_s: feed.history()?.step_s ?? 10,
      series: feed.history()?.series ?? {},
      values: feed.values(),
      temps: feed.snapshot()?.temps ?? [],
      volumes: feed.snapshot()?.volumes ?? [],
    }),
  )
  const findings = () => result().findings
  const critical = () => findings().some((f) => f.level === 'danger')
  const detail = () => findings()[0]?.text ?? 'CPU, memory, temperature and space checked'

  return (
    <Widget tone={critical() ? 'danger' : findings().length ? 'attention' : 'default'} open="root" testTag="health">
      <Ready tag="health" ready={feed.any()} error={feed.error()}>
        <Row gap={12} weight={1}>
          <Column gap={4} weight={1} justify="center">
            <Icon
              testTag="health-icon"
              name={critical() ? 'circle-alert' : findings().length ? 'triangle-alert' : 'shield-check'}
              size={22}
              tone={critical() ? 'danger' : findings().length ? 'warning' : 'success'}
            />
            <Text testTag="health-headline" role="heading" maxLines={1}>
              {headline(findings())}
            </Text>
            <Text testTag="health-detail" role="small" tone="muted" maxLines={w.size() === 'S' ? 3 : 2}>
              {detail()}
            </Text>
          </Column>
          <Show when={w.size() === 'M'}>
            <Column gap={6} width={150} justify="center" testTag="health-checks">
              <For each={CHECKS}>
                {(key) => {
                  // The rows stay; a sample changes their props.
                  const c = () => result().checks.find((x) => x.key === key)
                  return (
                    <Row gap={8} align="center" testTag={`health-${key}`}>
                      <StatusDot tone={DOTS[c()?.level ?? 'ok']} />
                      <Text role="small" weight={1} maxLines={1}>
                        {c()?.label ?? key}
                      </Text>
                      <Text role="smallStrong">{c()?.value ?? '–'}</Text>
                    </Row>
                  )
                }}
              </For>
            </Column>
          </Show>
        </Row>
      </Ready>
    </Widget>
  )
}
