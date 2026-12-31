/**
 * A station's board. The next trains with the time that is left, and under
 * them the platforms as lanes: a train is a stretch, so two that want the
 * same platform are seen before they meet. Moving one is a press. On a
 * computer the board is the one over the hall.
 */
import {
  Badge,
  Button,
  Card,
  Column,
  Countdown,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  type Hue,
  iii,
  Page,
  Row,
  Scroll,
  Show,
  StatusPanel,
  Text,
  Tiles,
  Timeline,
  Timestamp,
} from '@iii-dev/native-ui'

const MIN = 60_000

interface Train {
  id: string
  to: string
  line: string
  hue: Hue
  /** Minutes from now it leaves, and how late that is. */
  leaves: number
  late: number
  platform: number
  /** Minutes it stands at the platform. */
  stands: number
}

const TRAINS: Train[] = [
  { id: 't1', to: 'Porto', line: 'IC 523', hue: 'blue', leaves: 3, late: 0, platform: 2, stands: 9 },
  { id: 't2', to: 'Sintra', line: 'S 41', hue: 'green', leaves: 6, late: 0, platform: 4, stands: 6 },
  { id: 't3', to: 'Madrid', line: 'EC 9', hue: 'purple', leaves: 14, late: 8, platform: 1, stands: 16 },
  { id: 't4', to: 'Faro', line: 'IC 670', hue: 'amber', leaves: 24, late: 5, platform: 3, stands: 12 },
  { id: 't5', to: 'Coimbra', line: 'R 88', hue: 'teal', leaves: 29, late: 0, platform: 3, stands: 10 },
  { id: 't6', to: 'Sintra', line: 'S 43', hue: 'green', leaves: 36, late: 0, platform: 4, stands: 6 },
  { id: 't7', to: 'Porto', line: 'IC 525', hue: 'blue', leaves: 43, late: 0, platform: 2, stands: 9 },
]

function Root() {
  const now = Math.floor(Date.now() / MIN) * MIN + 40_000
  const [trains, setTrains] = createSignal(TRAINS)
  const [picked, setPicked] = createSignal('t4')
  const byTime = createMemo(() => [...trains()].sort((a, b) => a.leaves - b.leaves))
  /** Two trains at one platform at one time. */
  const clash = createMemo(() => {
    for (const a of byTime())
      for (const b of byTime())
        if (a.id !== b.id && a.platform === b.platform && a.leaves < b.leaves && b.leaves - b.stands < a.leaves)
          return { a, b, from: b.leaves - b.stands, to: a.leaves }
    return null
  })
  /** A lane for each platform, a stretch for each train that stands there. */
  const platforms = () =>
    [1, 2, 3, 4, 5].map((p) => {
      const here = byTime().filter((t) => t.platform === p)
      return {
        id: String(p),
        label: String(p),
        hue: here[0]?.hue,
        note: here.length ? undefined : 'Free',
        spans: here.map((t) => ({
          id: t.id,
          from: now + (t.leaves - t.stands) * MIN,
          to: now + t.leaves * MIN,
          parts: [{ state: 'done' as const, value: 1 }],
          label: t.to,
        })),
      }
    })
  const move = () => {
    const c = clash()
    if (!c) return
    setTrains(trains().map((t) => (t.id === c.b.id ? { ...t, platform: 5 } : t)))
    iii.ui.toast(`${c.b.line} to ${c.b.to} goes from platform 5`)
  }

  /** A computer's window is the board over the hall, with the platforms beside it. */
  const large = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const next = () => trains().find((t) => t.id === picked()) ?? byTime()[0]

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={12} padding={16}>
        <StatusPanel
          visible={!!clash()}
          variant="warn"
          headline={`Platform ${clash()?.a.platform} is taken twice`}
          detail={`${clash()?.a.line} is late, and ${clash()?.b.line} comes in before it leaves.`}
          action={
            <Button small kind="primary" onPress={move}>
              Use platform 5
            </Button>
          }
        />
        <Tiles
          ids={['board', 'lanes']}
          layouts={[
            { rows: [{ each: ['board', 'lanes'], min: 300 }] },
            {
              from: 720,
              rows: [
                {
                  cells: [
                    { w: 5, tiles: ['board'] },
                    { w: 6, tiles: ['lanes'] },
                  ],
                },
              ],
            },
          ]}
        >
          <Card gap={0}>
            <For each={byTime()}>
              {(t, i) => (
                <Column gap={0}>
                  <Divider visible={i() > 0} />
                  <Row gap={12} padding={[11, 0]}>
                    <Text role="display" size={26} width={24} tone={t.id === picked() ? 'default' : 'muted'}>
                      {String(t.platform)}
                    </Text>
                    <Column weight={1} gap={2}>
                      <Text role="strong" onPress={() => setPicked(t.id)}>
                        {t.to}
                      </Text>
                      <Row gap={6}>
                        <Badge hue={t.hue}>{t.line}</Badge>
                        <Text role="small" tone="attention" visible={t.late > 0}>
                          {`${t.late} min late`}
                        </Text>
                      </Row>
                    </Column>
                    <Column align="end" gap={1}>
                      <Timestamp at={now + t.leaves * MIN} style="time" role="strong" />
                      <Countdown kind="text" until={now + t.leaves * MIN} role="small" tone="muted" />
                    </Column>
                  </Row>
                </Column>
              )}
            </For>
          </Card>
          <Card gap={10}>
            <Text role="strong">The platforms, for the next hour</Text>
            <Timeline
              now
              nowLabel="Now"
              labelWidth={44}
              from={now - 12 * MIN}
              to={now + 48 * MIN}
              highlights={
                clash()
                  ? [
                      {
                        at: now + (clash()?.from ?? 0) * MIN,
                        for: ((clash()?.to ?? 0) - (clash()?.from ?? 0)) * MIN,
                        tone: 'warning',
                        label: 'Two trains',
                      },
                    ]
                  : []
              }
              onSelect={(_, train) => train && setPicked(train)}
              tracks={platforms()}
            />
          </Card>
        </Tiles>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={28} padding={16} align="stretch">
        <Column weight={1} gap={0}>
          <Row gap={16} padding={[0, 12, 10, 12]}>
            <Text role="small" tone="muted" width={96}>
              Leaves
            </Text>
            <Text role="small" tone="muted" weight={1}>
              To
            </Text>
            <Text role="small" tone="muted" width={74}>
              Train
            </Text>
            <Text role="small" tone="muted" width={56} align="end">
              Platform
            </Text>
          </Row>
          <For each={byTime()}>
            {(t) => (
              <Column weight={1} gap={0}>
                <Divider />
                <Row weight={1} gap={16} padding={[0, 12]}>
                  <Column width={96} gap={0}>
                    <Timestamp at={now + t.leaves * MIN} style="time" role="heading" />
                    <Countdown kind="text" until={now + t.leaves * MIN} role="small" tone="muted" />
                  </Column>
                  <Column weight={1} gap={0}>
                    <Text
                      role="display"
                      size={34}
                      tone={t.id === picked() ? 'default' : 'muted'}
                      onPress={() => setPicked(t.id)}
                    >
                      {t.to}
                    </Text>
                    <Text role="small" tone="attention" visible={t.late > 0}>
                      {`${t.late} min late`}
                    </Text>
                  </Column>
                  <Column width={74} align="start">
                    <Badge hue={t.hue}>{t.line}</Badge>
                  </Column>
                  <Text role="display" size={42} width={56} align="end" tone={t.platform === 5 ? 'success' : 'default'}>
                    {String(t.platform)}
                  </Text>
                </Row>
              </Column>
            )}
          </For>
        </Column>
        <Column width={572} gap={14}>
          <Card gap={4}>
            <Row justify="spaceBetween">
              <Text role="heading">{`${next().to} leaves in`}</Text>
              <Badge hue={next().hue}>{next().line}</Badge>
            </Row>
            <Countdown kind="digits" until={now + next().leaves * MIN} size={76} />
            <Text tone="muted">
              {`From platform ${next().platform}${next().late ? `, ${next().late} minutes late` : ', on time'}`}
            </Text>
          </Card>
          <Column weight={1} gap={8}>
            <Text role="strong">The platforms, for the next hour</Text>
            <Timeline
              now
              nowLabel="Now"
              labelWidth={40}
              from={now - 12 * MIN}
              to={now + 48 * MIN}
              highlights={
                clash()
                  ? [
                      {
                        at: now + (clash()?.from ?? 0) * MIN,
                        for: ((clash()?.to ?? 0) - (clash()?.from ?? 0)) * MIN,
                        tone: 'warning',
                        label: 'Two trains',
                      },
                    ]
                  : []
              }
              onSelect={(_, train) => train && setPicked(train)}
              tracks={platforms()}
            />
          </Column>
          <StatusPanel
            variant={clash() ? 'warn' : 'success'}
            headline={clash() ? `Platform ${clash()?.a.platform} is taken twice` : 'Every train has its platform'}
            detail={
              clash()
                ? `${clash()?.a.line} is late, and ${clash()?.b.line} comes in before it leaves.`
                : 'Nothing meets in the next hour.'
            }
            action={
              <Button small kind="primary" visible={!!clash()} onPress={move}>
                Use platform 5
              </Button>
            }
          />
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Departures" subtitle="Central station">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
