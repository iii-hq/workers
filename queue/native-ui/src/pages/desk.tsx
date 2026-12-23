/** The first page on a wide window: every queue on one scale, and beside them the one that is picked. */

import {
  Badge,
  Button,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { useAim } from '../aim'
import { FewButtons, isFew, Names, trialText, worksText } from '../few'
import { InsidersLine } from '../insiders'
import { Kinds, ManyButtons, MostSaid, manyText, queuesLine, shapeOf, troubled } from '../many'
import type { Queue } from '../model/api'
import { dated, kindText, timeOf, titleText, underText } from '../model/letters'
import { cutText, missedText, paceOf, type Scale, scaleOf, sentText, stands, waitOf, waits } from '../model/pace'
import { aboutText, clockTime, count, grouped, listText, MINUTE, whenText } from '../model/time'
import { PaceChart, RulesRow, WhenSent } from '../parts'
import {
  clock,
  deadCount,
  deadKnown,
  everyQueue,
  hueOfQueue,
  insiders,
  lettersOf,
  now,
  overview,
  queueOf,
  queues,
  readingOf,
  sinceLastVisit,
  trialOf,
  useLetters,
} from '../store'
import {
  type Ask,
  Headline,
  Inset,
  PutBackSheet,
  pageWidth,
  panelWidth,
  Section,
  SIDE,
  Stale,
  transportName,
  untold,
  Waiting,
} from '../ui'
import { NoneButInsiders } from './needs'
import { queueHeadline } from './queue'

const PANEL = 384
const CELL = { wait: 84, line: 72, rate: 104 }
const GAP = 12
/** A row's own padding, its stroke and name, and what gave up beside it. */
const NAME = 300
/** The same without what gave up, which goes under the name. */
const BARE = 200
/** One more badge beside the name, with its gap. */
const BADGE = 92
/** What the chart gives up, while it can, for why a queue stands still: that is under the name, beside the badge. */
const WHY = 60
/** Under this a chart says nothing. */
const CHART = 160

export function DeskPage() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const [text, setText] = createSignal('')
  const [moment, setMoment] = createSignal<number | null>(null)
  const [ask, setAsk] = createSignal<Ask | null>(null)
  const [open, setOpen] = createSignal(false)
  const words = () => text().trim().toLowerCase()
  const shown = () => (words() ? everyQueue().filter((q) => q.name.toLowerCase().includes(words())) : queues())
  /** The ones inside other workers, once their line is open. */
  const inside = () => (open() && !words() ? insiders() : [])
  const drawn = () => [...shown(), ...inside()]
  /** The picked one, else where most gave up, else the first. */
  const top = () => queueOf(picked()) ?? troubled()[troubled().length - 1] ?? queues()[0]
  useLetters(() => (top() ? [top().name] : []))
  const dead = () => troubled().reduce((n, q) => n + deadCount(q), 0)
  const subtitle = () => {
    const since = sinceLastVisit()
    const said = since
      ? `${grouped(since.done)} done${since.gaveUp ? ` and ${grouped(since.gaveUp)} gave up` : ''} since ${whenText(clock(), since.since, now())}`
      : null
    return [queuesLine(), said].filter(Boolean).join(' · ') || undefined
  }
  /** The name comes first. Without room, what the panel tells too goes: the pace, then what is in line. */
  const room = () => pageWidth() - panelWidth(PANEL) - CELL.wait - GAP
  const still = createMemo(() => drawn().filter((q) => stands(q, now())))
  /** One that stands still, and where some gave up too, has two badges. */
  const names = () => NAME + (still().some((q) => deadCount(q) > 0) ? BADGE : 0)
  const tight = () => room() - CELL.line - CELL.rate - 2 * GAP < names()
  const line = () => room() - CELL.line - GAP >= BARE
  /** What is left for the chart once the panel and the cells are drawn. */
  const chart = () => {
    const width = room() - names() - CELL.line - CELL.rate - 4 * GAP
    return width >= CHART ? Math.min(Math.max(width - (still().length ? WHY : 0), CHART), 640) : 0
  }
  const rates = () => !tight() && queues().some((q) => q.recent)
  const measured = () => [...queues(), ...inside()]
  const scale = createMemo(() => scaleOf(measured()))
  const cut = () => cutText(measured(), scale(), clock())
  /** All are counted from the same moment, except one that came later. */
  const longest = () => Math.max(0, ...queues().map((q) => paceOf(q)?.span ?? 0))
  const since = () => (longest() < 5 * MINUTE ? `counted since ${clockTime(clock(), now() - longest())}` : 'last 5 min')
  const move = (by: number) => {
    const all = drawn()
    const i = all.findIndex((q) => q.name === top()?.name)
    const next = all[Math.max(0, Math.min(all.length - 1, i + by))]
    if (next) setPicked(next.name)
  }
  const goThrough = (name: string | undefined) => {
    if (name) void iii.nav.push('gave-up', { queue: name })
  }
  const keys = (id: string) => {
    if (id === 'down') move(1)
    else if (id === 'up') move(-1)
    else if (id === 'open' && top()) {
      if (deadCount(top())) goThrough(top().name)
      else void iii.nav.push('queue', { queue: top().name })
    }
  }
  const row = (name: string) => (
    <Show when={queueOf(name)}>
      {(of) => (
        <DeskRow
          queue={of()}
          selected={top()?.name === name}
          chart={rates() ? chart() : 0}
          rates={rates()}
          line={line()}
          tight={tight()}
          scale={scale()}
          moment={moment()}
          onMoment={setMoment}
          onPress={() => setPicked(name)}
        />
      )}
    </Show>
  )
  return (
    <Page
      title="Queue"
      subtitle={subtitle()}
      shortcuts={[
        { id: 'down', keys: 'arrowdown', label: 'Next queue' },
        { id: 'up', keys: 'arrowup', label: 'Queue before' },
        { id: 'open', keys: 'enter', label: 'Open the queue' },
      ]}
      onShortcut={keys}
      actions={
        <Row gap={8} align="center">
          <TextField
            testTag="search-field"
            width={220}
            clearable
            autocorrect={false}
            leadingIcon="search"
            placeholder="Find a queue"
            visible={queues().length > 0}
            value={text()}
            onChange={setText}
          />
          <IconButton testTag="send" icon="send" label="Send one by hand" onPress={() => void iii.nav.push('send')} />
          <Button
            testTag="all-dead"
            kind="outline"
            icon="inbox"
            visible={dead() > 0}
            onPress={() => goThrough(troubled()[troubled().length - 1]?.name)}
          >
            {`${grouped(dead())} gave up`}
          </Button>
        </Row>
      }
    >
      <Show when={overview()} fallback={<Waiting />}>
        <Show when={top()} fallback={<NoneButInsiders />}>
          {(q) => (
            <Row weight={1} align="stretch">
              <Scroll weight={1} testTag="desk">
                <Column padding={[8, 16, 0, 16]}>
                  <Stale />
                </Column>
                <Row gap={12} padding={[12, 16]} testTag="desk-header">
                  <Text role="small" tone="muted" weight={1}>
                    Queue
                  </Text>
                  <Text role="small" tone="muted" width={CELL.wait} testTag="desk-wait-title">
                    Wait now
                  </Text>
                  <Text role="small" tone="muted" width={CELL.line} visible={line()} testTag="desk-line-title">
                    In line
                  </Text>
                  <Text
                    role="small"
                    tone="muted"
                    width={CELL.rate}
                    visible={rates()}
                    maxLines={1}
                    testTag="desk-rate-title"
                  >
                    {moment() === null ? 'A minute' : clockTime(clock(), moment() as number, true)}
                  </Text>
                  <Row gap={6} align="center" width={chart()} visible={rates() && chart() > 0}>
                    <Show when={chart() > 260}>
                      <Text role="small" tone="muted" maxLines={1}>
                        arrive above, done below
                      </Text>
                    </Show>
                    <Text role="small" tone="muted" align="end" weight={1} maxLines={1} testTag="desk-since">
                      {since()}
                    </Text>
                  </Row>
                </Row>
                <Divider />
                <For each={shown().map((s) => s.name)}>{row}</For>
                <Show when={!words() && insiders().length}>
                  <InsidersLine onPress={() => setOpen(!open())} />
                  <Divider />
                  <For each={inside().map((s) => s.name)}>{row}</For>
                </Show>
                <Show when={!shown().length}>
                  <EmptyState testTag="none-found" icon="search" title={`No queue called ${text().trim()}`} />
                </Show>
                <Text role="small" tone="muted" padding={16} visible={rates() && chart() > 0 && shown().length > 1}>
                  All on the same scale: when more goes down than up, the line gets shorter. Press a moment to compare
                  them.
                </Text>
                <Text
                  role="small"
                  tone="muted"
                  padding={[0, 16, 16, 16]}
                  visible={!!cut() && chart() > 0}
                  testTag="cut"
                >
                  {`The amber bar is cut short: ${cut() ?? ''}.`}
                </Text>
              </Scroll>
              <Divider vertical />
              <Scroll width={panelWidth(PANEL)} gap={20} padding={[16, 0, 32, 0]} testTag="desk-panel">
                <Panel queue={q()} picked={picked()} ask={setAsk} />
              </Scroll>
            </Row>
          )}
        </Show>
      </Show>
      <PutBackSheet ask={ask()} onClose={() => setAsk(null)} />
    </Page>
  )
}

function DeskRow(props: {
  queue: Queue
  selected: boolean
  rates: boolean
  /** Whether what is in line has its cell. */
  line: boolean
  /** What gave up goes under the name: there is no room beside it. */
  tight: boolean
  /** The chart's width; 0: there is no room for one. */
  chart: number
  scale: Scale
  moment: number | null
  onMoment: (at: number | null) => void
  onPress: () => void
}) {
  const q = () => props.queue
  const wait = () => waitOf(q())
  const pace = () => paceOf(q())
  const gaveUp = () => `${grouped(deadCount(q()))} gave up`
  const dead = () => deadCount(q()) > 0
  const still = () => stands(q(), now())
  /** Under the name, with what the badges say where there is no room for them: the graver first. */
  const under = (): { text?: string; tone?: 'danger' | 'warning' | 'secondary' } => {
    const missed = missedText(q())
    if (props.tight) {
      if (still() && dead()) return { text: `stands still, ${gaveUp()}`, tone: 'danger' }
      if (still()) return { text: ['stands still', missed].filter(Boolean).join(': '), tone: 'warning' }
      if (dead()) return { text: gaveUp(), tone: 'danger' }
    } else if (still() && missed) return { text: missed, tone: 'secondary' }
    else if (dead()) return {}
    return { text: missed ?? (deadKnown(q()) ? 'nothing gave up' : `${transportName()} doesn’t say more`) }
  }
  const rate = (n: number | undefined) => (n === undefined ? '' : n > 0 && n < 1 ? n.toFixed(1) : grouped(n))
  /** What the picked moment had, or what a minute has. */
  const counts = (): [string, string] | null => {
    const p = pace()
    const r = q().recent
    if (props.moment !== null && r) {
      const i = r.done.length - 1 - Math.round((r.until - r.every - props.moment) / r.every)
      return [`${grouped(r.arrived[i] ?? 0)} arrived`, `${grouped(r.done[i] ?? 0)} done`]
    }
    return p && [`${rate(p.arrive)} arrive`, `${rate((p.done * 60_000) / p.span)} done`]
  }
  return (
    <>
      <ListRow
        testTag={`desk-${q().name}`}
        hue={hueOfQueue(q().name)}
        selected={props.selected}
        title={q().name}
        subtitle={under().text}
        subtitleTone={under().tone}
        onPress={props.onPress}
        trailing={
          <Row gap={12} align="center">
            <Badge variant="warn" visible={still() && !props.tight} testTag={`desk-${q().name}-still`}>
              stands still
            </Badge>
            <Badge variant="alert" visible={dead() && !props.tight} testTag={`desk-${q().name}-dead`}>
              {gaveUp()}
            </Badge>
            <Text role="large" width={CELL.wait} tone={wait() ? 'default' : 'muted'} maxLines={1}>
              {q().waiting === null || wait() === null
                ? '–'
                : wait()
                  ? aboutText(wait() as number)
                      .replace('about ', '')
                      .replace('less than a minute', '< 1 min')
                  : 'none'}
            </Text>
            <Text
              role="large"
              width={CELL.line}
              visible={props.line}
              tone={q().waiting ? 'default' : 'muted'}
              maxLines={1}
            >
              {q().waiting === null ? '–' : grouped(q().waiting as number)}
            </Text>
            <Column width={CELL.rate} visible={props.rates}>
              <Text role="codeSmall" tone="muted" maxLines={1}>
                {counts()?.[0] ?? ''}
              </Text>
              <Text role="codeSmall" maxLines={1}>
                {counts()?.[1] ?? ''}
              </Text>
            </Column>
            <Show when={props.chart > 0}>
              <Column width={props.chart} height={72}>
                <PaceChart
                  queue={q()}
                  width={props.chart}
                  height={72}
                  scale={props.scale}
                  quiet
                  moment={props.moment}
                  onMoment={props.onMoment}
                />
              </Column>
            </Show>
          </Row>
        }
      />
      <Divider />
    </>
  )
}

/** The picked queue: what its page and its card say, in one column. */
function Panel(props: { queue: Queue; picked: string | null; ask: (ask: Ask) => void }) {
  const q = () => props.queue
  const name = () => q().name
  const letters = () => lettersOf(name())
  const aim = useAim({
    letters,
    // Until the person picks one, it goes to where most gave up.
    what: () => `${name()}\n${shapeOf(q())}`,
    by: () => [props.picked],
  })
  const dead = () => deadCount(q())
  const FIRST = 6
  return (
    <>
      <Inset gap={20}>
        <Row gap={8} align="center">
          <Icon name="layers" size={16} hue={hueOfQueue(name())} />
          <Text role="large" weight={1} maxLines={1} testTag="panel-name">
            {name()}
          </Text>
          <IconButton
            testTag="panel-open"
            icon="arrow-right"
            label="Open its page"
            size={18}
            onPress={() => void iii.nav.push('queue', { queue: name() })}
          />
        </Row>
        <Headline small testTag="panel-headline" text={queueHeadline(q())} />
        <Text tone="muted" visible={!!untold(q())}>
          {untold(q()) ?? ''}
        </Text>
      </Inset>
      <Show when={dead() > 0 || trialOf(name())}>
        <Show
          when={isFew(q())}
          fallback={
            <>
              <WhenSent queue={q()} title={`${grouped(dead())} GAVE UP`} silent />
              <Inset gap={20}>
                <Kinds queue={name()} />
                <Text tone="secondary" testTag="panel-text">
                  {manyText(q())}
                </Text>
                <MostSaid queue={name()} />
                <ManyButtons queue={q()} aim={aim} ask={props.ask} look="Go through them" />
              </Inset>
              <Section title="FIRST TO GIVE UP" aside={`all ${grouped(dead())}`} testTag="panel-first" rows>
                <Column>
                  <For each={letters().slice(0, FIRST)}>
                    {(l) => (
                      <>
                        <ListRow
                          testTag={`first-${l.id}`}
                          time={timeOf(l) ?? undefined}
                          title={titleText(l, readingOf(name()))}
                          trailing={
                            <Text role="small" tone="muted" maxLines={1}>
                              {dated(l, kindText(l, readingOf(name())), clock(), now())}
                            </Text>
                          }
                          onPress={() => void iii.nav.push('gave-up', { queue: name(), id: l.id })}
                        />
                        <Divider />
                      </>
                    )}
                  </For>
                </Column>
              </Section>
            </>
          }
        >
          <Inset gap={20}>
            <Names queue={q()} />
            <Text tone="secondary" testTag="panel-text">
              {(() => {
                const trial = trialOf(name())
                if (trial) return trialText(q(), trial)
                return [sentText(letters(), clock(), now()), waits(q(), now()) ? worksText(q()) : null]
                  .filter(Boolean)
                  .join(' ')
              })()}
            </Text>
            <Text role="small" tone="muted" visible={letters().length > 0}>
              {listText(
                [...new Set(letters().map((l) => underText(l, readingOf(name()), clock(), now())))]
                  .filter(Boolean)
                  .slice(0, 2),
              )}
            </Text>
            <MostSaid queue={name()} />
            <FewButtons queue={q()} aim={aim} look={() => void iii.nav.push('gave-up', { queue: name() })} />
          </Inset>
        </Show>
      </Show>
      <Show when={!q().unheard}>
        <RulesRow queue={q()} />
      </Show>
      <Text role="small" tone="muted" padding={[0, SIDE]} visible={dead() === 0} testTag="panel-quiet">
        {q().delivered === null ? '' : `Nothing gave up. ${count(q().delivered as number, 'message')} handled in all.`}
      </Text>
    </>
  )
}
