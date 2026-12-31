/**
 * A page for the middle of the night. What is broken takes the top, with the
 * one thing to do about it; everything that works is a line of small blocks.
 * Taking it and fixing it are the same button, and the page calms down. A
 * larger window adds the log, line by line, and who else is on call.
 */
import {
  Avatar,
  Blocks,
  Button,
  Card,
  Chart,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  Icon,
  iii,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Spine,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'

type Stage = 'broken' | 'taken' | 'fixed'

const POINTS = 32
const OTHERS = 17
const START = Date.now() - 11 * 60_000

const SERVICES = [
  'Accounts',
  'Cart',
  'Chat',
  'Coupons',
  'Images',
  'Invoices',
  'Login',
  'Mail',
  'Maps',
  'Prices',
  'Reports',
  'Returns',
  'Reviews',
  'Search',
  'Shipping',
  'Stock',
  'Taxes',
]
/** A line of the log: the bank's answer to a payment. */
function lineOf(i: number, works: boolean): string {
  const at = `03:12:${String((4 + i * 3) % 60).padStart(2, '0')}`
  const order = 88_121 + i * 7
  return works
    ? `${at} payments@41 ok    order ${order} paid`
    : `${at} payments@42 error order ${order} the bank says "unknown currency"`
}

function Root() {
  const [stage, setStage] = createSignal<Stage>('broken')
  const [fixedAt, setFixedAt] = createSignal(0)
  const [lines, setLines] = createSignal(Array.from({ length: 9 }, (_, i) => lineOf(i, false)))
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
      setLines([...lines(), lineOf(lines().length, stage() === 'fixed')].slice(-40))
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

  /** A computer's window is the whole room: what broke, its log, the others and what was done. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)

  const Small = () => (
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
            ...(stage() === 'fixed' ? [{ mark: 'done' as const, label: 'Now', tone: 'success' as const }] : []),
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall()} gap={20} padding={16}>
        <Card tone={calm() ? 'success' : 'danger'}>
          <Row gap={20} padding={[4, 8]}>
            <Icon name={calm() ? 'circle-check' : 'triangle-alert'} size={44} tone={calm() ? 'success' : 'danger'} />
            <Column weight={1} gap={0}>
              <Text role="display" size={38}>
                {calm() ? 'Paying works again' : 'People can’t pay'}
              </Text>
              <Row gap={5}>
                <Text tone="muted">{calm() ? 'It took' : 'For'}</Text>
                <Timestamp at={START} style="elapsed" role="body" tone="muted" />
                <Text tone="muted">
                  {calm() ? 'and every payment goes through' : `and ${failing()} payments fail every minute`}
                </Text>
              </Row>
            </Column>
            <Button
              kind={stage() === 'taken' ? 'primary' : 'destructive'}
              visible={stage() !== 'fixed'}
              icon={stage() === 'broken' ? 'hand' : 'history'}
              onPress={press}
            >
              {stage() === 'broken' ? 'I have it' : 'Go back to version 41'}
            </Button>
          </Row>
        </Card>
        <Row weight={1} gap={roomy() ? 28 : 20} align="stretch">
          <Column weight={1} gap={14}>
            <Row justify="spaceBetween">
              <Text role="strong">Payments that failed</Text>
              <Text role="small" tone="muted">
                the last 32 minutes
              </Text>
            </Row>
            <Chart
              kind="bar"
              weight={3}
              series={errors()}
              tones={errors().map((n) => (n > 10 ? 'danger' : n > 0 ? 'warning' : 'success'))}
              zeros
              axes
              min={0}
              max={52}
              ticks={[
                { x: 0, label: '02:41' },
                { x: 14, label: 'Payments 42' },
                { x: 31, label: 'Now' },
              ]}
              a11yLabel="Payments that failed, by minute"
            />
            <Column weight={2}>
              <CodeView text={lines().slice(-8).join('\n')} language="log" />
            </Column>
          </Column>
          <Column width={250} gap={16}>
            <Text role="strong">What happened</Text>
            <Spine
              labelWidth={48}
              gap={22}
              items={[
                { mark: 'done', label: '03:01', tone: 'muted' },
                { mark: 'dot', label: '03:02', tone: 'danger' },
                stage() === 'broken'
                  ? { mark: 'ask', label: 'Now', tone: 'attention' }
                  : { mark: 'done', label: '03:12', tone: 'muted' },
                ...(stage() === 'fixed' ? [{ mark: 'done' as const, label: 'Now', tone: 'success' as const }] : []),
              ]}
            >
              <Column gap={2}>
                <Text role="strong">Payments 42 went out</Text>
                <Text role="small" tone="muted">
                  One change: “retry with the new bank client”
                </Text>
              </Column>
              <Column gap={2}>
                <Text role="strong">The first one failed</Text>
                <Text role="small" tone="muted">
                  The bank answers “unknown currency”
                </Text>
              </Column>
              <Column gap={2}>
                <Text role="strong">{stage() === 'broken' ? 'Nobody has it yet' : 'You have it'}</Text>
                <Text role="small" tone="muted">
                  {stage() === 'broken' ? 'It calls Noor in 4 minutes' : 'Nobody else had to be called'}
                </Text>
              </Column>
              {stage() === 'fixed' ? (
                <Column gap={2}>
                  <Text role="strong">Back to version 41</Text>
                  <Timestamp at={fixedAt()} role="small" tone="muted" />
                </Column>
              ) : null}
            </Spine>
            <Column weight={1} />
            <Divider />
            <Text role="strong">Who is on call</Text>
            <For
              each={[
                { name: 'You', hue: 'blue' as const, when: 'until eight' },
                { name: 'Noor', hue: 'purple' as const, when: 'if you don’t answer' },
                { name: 'Elio', hue: 'amber' as const, when: 'from eight on' },
              ]}
            >
              {(who, i) => (
                <Row gap={10}>
                  <Avatar name={who.name} hue={who.hue} size={32} status={i() === 0 ? 'ok' : undefined} />
                  <Text weight={1}>{who.name}</Text>
                  <Text role="small" tone="muted">
                    {who.when}
                  </Text>
                </Row>
              )}
            </For>
          </Column>
          <Column width={200} gap={0} justify="spaceBetween" visible={roomy()}>
            <Row gap={8}>
              <StatusDot tone={calm() ? 'ok' : 'alert'} />
              <Text role="strong">Payments</Text>
            </Row>
            <Divider />
            <For each={SERVICES}>
              {(name) => (
                <Row gap={8}>
                  <StatusDot tone="ok" />
                  <Text role="small" weight={1}>
                    {name}
                  </Text>
                </Row>
              )}
            </For>
          </Column>
        </Row>
      </Column>
    </Scroll>
  )

  return (
    <Page title={calm() ? 'All quiet' : 'On call'} subtitle="Tuesday, 03:12">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
