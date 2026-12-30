/**
 * A page for the middle of the night. What is broken takes the top, with the
 * one thing to do about it; everything that works is a line of small blocks.
 * Taking it and fixing it are the same button, and the page calms down.
 */
import {
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  Icon,
  iii,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Spine,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'

type Stage = 'broken' | 'taken' | 'fixed'

const POINTS = 32
const OTHERS = 17
const START = Date.now() - 11 * 60_000

function Root() {
  const [stage, setStage] = createSignal<Stage>('broken')
  const [fixedAt, setFixedAt] = createSignal(0)
  const [errors, setErrors] = createSignal(
    Array.from({ length: POINTS }, (_, i) =>
      i < 14 ? (i % 5 === 0 ? 1 : 0) : Math.min(46, (i - 13) * 5 + (i % 3) * 4),
    ),
  )
  onMount(() => {
    const timer = setInterval(() => {
      const last = errors()[POINTS - 1]
      const next = stage() === 'fixed' ? Math.floor(last * 0.55) : 38 + Math.round(Math.random() * 12)
      setErrors([...errors().slice(1), next])
    }, 900)
    onCleanup(() => clearInterval(timer))
  })
  const calm = createMemo(() => stage() === 'fixed' && errors()[POINTS - 1] < 2)
  const failing = () => errors()[POINTS - 1]

  const press = () => {
    if (stage() === 'broken') return setStage('taken')
    setStage('fixed')
    setFixedAt(Date.now())
    iii.ui.toast('Payments went back to version 41')
  }

  return (
    <Page title={calm() ? 'All quiet' : 'On call'} subtitle="Tuesday, 03:12">
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <Card tone={calm() ? 'success' : 'danger'} gap={12}>
            <Row gap={8}>
              <Icon name={calm() ? 'circle-check' : 'triangle-alert'} size={18} tone={calm() ? 'success' : 'danger'} />
              <Text role="smallStrong" tone={calm() ? 'success' : 'danger'} weight={1}>
                {calm() ? 'Paying works again' : 'People can’t pay'}
              </Text>
              <Timestamp at={START} style="elapsed" role="small" tone="muted" />
            </Row>
            <Row gap={8} align="end">
              <Text role="display" size={64}>
                {String(failing())}
              </Text>
              <Column padding={[0, 0, 12, 0]}>
                <Text role="small" tone="muted">
                  payments fail
                </Text>
                <Text role="small" tone="muted">
                  every minute
                </Text>
              </Column>
            </Row>
            <Chart
              kind="bar"
              height={92}
              series={errors()}
              tones={errors().map((n) => (n > 10 ? 'danger' : n > 0 ? 'warning' : 'success'))}
              zeros
              a11yLabel="Payments that failed, by minute"
            />
            <Button
              kind={stage() === 'taken' ? 'primary' : 'destructive'}
              visible={stage() !== 'fixed'}
              icon={stage() === 'broken' ? 'hand' : 'history'}
              onPress={press}
            >
              {stage() === 'broken' ? 'I have it' : 'Go back to version 41'}
            </Button>
          </Card>

          <Column gap={8}>
            <Row justify="spaceBetween">
              <Text role="strong">{`The other ${OTHERS} are fine`}</Text>
              <Text role="small" tone="muted">
                checked every 10 s
              </Text>
            </Row>
            <Blocks
              label={`${OTHERS} services work`}
              hue="green"
              items={[
                ...Array.from({ length: OTHERS }, () => ({ state: 'done' as const })),
                { state: calm() ? ('done' as const) : ('todo' as const), ask: !calm(), label: 'Payments' },
              ]}
            />
          </Column>

          <Spine
            gap={14}
            items={[
              { mark: 'done', label: '03:01', tone: 'muted' },
              { mark: 'dot', label: '03:02', tone: 'danger' },
              stage() === 'broken'
                ? { mark: 'ask', label: 'Now', tone: 'attention' }
                : { mark: 'done', label: '03:12', tone: 'muted' },
              ...(stage() === 'fixed' ? [{ mark: 'now' as const, label: 'Now', tone: 'success' as const }] : []),
            ]}
          >
            <Column gap={2}>
              <Text role="smallStrong">Payments 42 went out</Text>
              <Text role="small" tone="muted">
                One change: “retry with the new bank client”
              </Text>
            </Column>
            <Column gap={2}>
              <Text role="smallStrong">The first payment failed</Text>
              <Text role="small" tone="muted">
                The bank answers “unknown currency”
              </Text>
            </Column>
            <Column gap={2}>
              <Text role="smallStrong">{stage() === 'broken' ? 'Nobody has it yet' : 'You have it'}</Text>
              <Text role="small" tone="muted">
                {stage() === 'broken' ? 'It calls Noor in 4 minutes' : 'Nobody else had to be called'}
              </Text>
            </Column>
            {stage() === 'fixed' ? (
              <Column gap={2}>
                <Text role="smallStrong">Back to version 41</Text>
                <Timestamp at={fixedAt()} role="small" tone="muted" />
              </Column>
            ) : null}
          </Spine>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
