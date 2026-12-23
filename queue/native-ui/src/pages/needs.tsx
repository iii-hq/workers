/** What needs you: the queues where messages gave up, each with what to do about it; the rest in two lines. */

import {
  type Accessor,
  Badge,
  Button,
  Card,
  Column,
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
} from '@iii-dev/native-ui'
import { useAim } from '../aim'
import { FewButtons, isFew, Names, trialText, worksText } from '../few'
import { Insiders } from '../insiders'
import { headline, Kinds, ManyButtons, MostSaid, manyText, queuesLine, shapeOf, stuckText, troubled } from '../many'
import type { Queue } from '../model/api'
import {
  clearText,
  lineText,
  missedText,
  moveOf,
  moveText,
  namesText,
  sentText,
  unheardText,
  waitOf,
  waits,
} from '../model/pace'
import { count, grouped, plural, whenText } from '../model/time'
import {
  clock,
  deadCount,
  deadOf,
  hueOfQueue,
  insiders,
  lettersOf,
  loadDead,
  now,
  onlyAll,
  overview,
  queueOf,
  queues,
  sinceLastVisit,
  trialOf,
  useLetters,
} from '../store'
import { AllBack, type Ask, Headline, Inset, isWide, PutBackSheet, Section, Stale, transportName, Waiting } from '../ui'
import { DeskPage } from './desk'

function QueueCard(props: {
  queue: Queue
  ask: (ask: Ask) => void
  /** The cards above it: as one comes or goes, this one is under another finger. */
  above: string
}) {
  const name = () => props.queue.name
  const aim = useAim({ letters: () => lettersOf(name()), what: () => `${props.above}\n${shapeOf(props.queue)}` })
  const open = () => void iii.nav.push('queue', { queue: name() })
  const dead = () => deadOf(name())
  const few = () => isFew(props.queue)
  const text = () => {
    const trial = trialOf(name())
    if (few() && trial) return trialText(props.queue, trial)
    if (!few()) return manyText(props.queue)
    const alone = props.queue.unheard ? unheardText(props.queue) : null
    return [sentText(lettersOf(name()), clock(), now()), worksText(props.queue), alone].filter(Boolean).join(' ')
  }
  return (
    <Card testTag={`card-${name()}`} gap={12} onPress={open}>
      <Row gap={8} align="center">
        <Text role="large" maxLines={1} testTag={`card-${name()}-name`}>
          {name()}
        </Text>
        <Badge variant="alert" testTag={`card-${name()}-dead`}>
          {`${grouped(deadCount(props.queue))} gave up`}
        </Badge>
        <Column weight={1} />
        <Icon name="chevron-right" size={16} tone="muted" />
      </Row>
      <Show
        when={lettersOf(name()).length > 0 || trialOf(name())}
        fallback={
          <Show
            when={dead()?.error}
            fallback={
              <Text tone="muted" testTag={`card-${name()}-reading`}>
                {dead() ? 'They are on their way.' : 'Reading them.'}
              </Text>
            }
          >
            {(error: Accessor<string>) => (
              <Show
                when={onlyAll(props.queue)}
                fallback={
                  <Row gap={8} align="center">
                    <Text tone="muted" weight={1}>
                      {`Couldn’t read them: ${error()}`}
                    </Text>
                    <Button small testTag={`reread-${name()}`} onPress={() => void loadDead(name())}>
                      Retry
                    </Button>
                  </Row>
                }
              >
                <Text tone="muted">{`Couldn’t read them: ${error()}`}</Text>
                <Row gap={8}>
                  <AllBack queue={name()} testTag={`back-${name()}`} weight={1} />
                  <Button kind="outline" testTag={`reread-${name()}`} onPress={() => void loadDead(name())}>
                    Retry
                  </Button>
                </Row>
              </Show>
            )}
          </Show>
        }
      >
        <Show when={few()} fallback={<Kinds queue={name()} />}>
          <Names queue={props.queue} />
        </Show>
        <Text tone="secondary" testTag={`card-${name()}-text`}>
          {text()}
        </Text>
        <MostSaid queue={name()} />
        <Show when={few()} fallback={<ManyButtons queue={props.queue} aim={aim} ask={props.ask} />}>
          <FewButtons
            queue={props.queue}
            aim={aim}
            look={() => void iii.nav.push('message', { queue: name(), id: lettersOf(name())[0]?.id ?? '' })}
          />
        </Show>
      </Show>
    </Card>
  )
}

/** The queues that need nobody: the ones with a line each on its own, the others in one row that opens. */
function Rest() {
  const [open, setOpen] = createSignal(false)
  const lines = () => queues().filter((q) => waits(q, now()))
  const others = () => queues().filter((q) => !waits(q, now()) && deadCount(q) === 0)
  const title = () => {
    const all = others()
    const are = (...moves: string[]) => all.filter((q) => moves.includes(moveOf(q, now()))).length
    const hushed = are('unknown')
    if (hushed) {
      const who = hushed === all.length ? count(hushed, 'queue') : `${hushed} of these ${all.length} queues`
      return `${transportName()} doesn’t say how ${who} ${plural(hushed, 'does', 'do')}`
    }
    // The worker's first half minute, or a transport that counts nothing: what waits is known, the pace is not.
    if (are('counting', 'untimed')) {
      return `${count(all.length, 'queue')} ${plural(all.length, 'has', 'have')} no wait`
    }
    const quiet = all.filter((q) => moveOf(q, now()) === 'quiet').length
    const moving = all.length - quiet
    // One step of another worker's holds the ones behind it, for nobody knows how long.
    const none = all.some((q) => waitOf(q) === null) ? '' : ', no wait'
    if (!quiet) return `${count(moving, 'queue')} ${plural(moving, 'moves', 'move')}${none}`
    if (!moving) return `${count(quiet, 'queue')} ${plural(quiet, 'is', 'are')} quiet`
    return `${count(moving, 'queue')} ${plural(moving, 'moves', 'move')}, ${quiet} ${plural(quiet, 'is', 'are')} quiet`
  }
  const LINES = {
    shorter: 'is catching up',
    longer: 'is falling behind',
    stopped: 'stands still',
    held: 'finishes none',
    counting: 'has a line',
    untimed: 'has a line',
    unheard: 'has nobody listening',
  }
  // One that is here and moves has some that wait for a function nobody runs.
  const lineTitle = (q: Queue) =>
    `${q.name} ${LINES[moveOf(q, now()) as keyof typeof LINES] ?? (missedText(q) ? 'has a line' : 'keeps up')}`
  const done = () => {
    const since = sinceLastVisit()
    return since?.done ? `${grouped(since.done)} done since ${whenText(clock(), since.since, now())}` : null
  }
  const heading = () => (troubled().length && !stuckText() ? 'NOTHING TO DO HERE' : 'THE QUEUES')
  return (
    <Section title={heading()} aside={done()} testTag="rest" rows>
      <Column>
        <For each={lines()}>
          {(q) => (
            <>
              <ListRow
                testTag={`line-${q.name}`}
                hue={hueOfQueue(q.name)}
                title={lineTitle(q)}
                subtitle={lineText(q, now())}
                trailing={
                  <Text role="codeSmall" tone="muted" maxLines={1}>
                    {clearText(q, clock(), now()) ?? ''}
                  </Text>
                }
                onPress={() => void iii.nav.push('queue', { queue: q.name })}
              />
              <Divider />
            </>
          )}
        </For>
        <Show when={others().length > 1}>
          <ListRow
            testTag="others"
            hue="green"
            title={title()}
            subtitle={namesText(others().map((q) => q.name))}
            trailing={<Icon name="chevrons-up-down" size={16} tone="muted" />}
            onPress={() => setOpen(!open())}
          />
          <Divider />
        </Show>
        <For each={open() || others().length === 1 ? others() : []}>
          {(q) => (
            <>
              <ListRow
                testTag={`other-${q.name}`}
                hue={hueOfQueue(q.name)}
                title={q.name}
                subtitle={q.waiting === null ? `${transportName()} doesn’t say more` : moveText(q, now())}
                chevron
                onPress={() => void iii.nav.push('queue', { queue: q.name })}
              />
              <Divider />
            </>
          )}
        </For>
      </Column>
    </Section>
  )
}

export function NoQueues() {
  const redis = () => overview()?.adapter === 'redis'
  return (
    <EmptyState
      testTag="empty"
      icon="layers"
      title={redis() ? 'Redis keeps no queues' : 'No queues yet'}
      description={
        redis()
          ? 'This engine’s queues go through Redis, which hands messages on and keeps none: there is no line to show, and nothing gives up here.'
          : 'One shows up here when a worker listens to a topic, or when a queue is defined.'
      }
      actions={
        <Button testTag="empty-send" small icon="send" onPress={() => void iii.nav.push('send')}>
          Send one by hand
        </Button>
      }
    />
  )
}

/** No queue that somebody made: said, with the ones inside other workers after it. */
export function NoneButInsiders() {
  return (
    <Show when={insiders().length} fallback={<NoQueues />}>
      <Scroll gap={24} padding={[16, 0, 32, 0]}>
        <NoQueues />
        <Insiders />
      </Scroll>
    </Show>
  )
}

export function RootPage() {
  return (
    <Show when={isWide()} fallback={<NeedsPage />}>
      <DeskPage />
    </Show>
  )
}

function NeedsPage() {
  useLetters(() =>
    queues()
      .filter((q) => q.dead)
      .map((q) => q.name),
  )
  const [ask, setAsk] = createSignal<Ask | null>(null)
  const names = () => troubled().map((q) => q.name)
  return (
    <Page
      title="Queue"
      subtitle={queuesLine()}
      actions={
        <>
          <IconButton testTag="send" icon="send" label="Send one by hand" onPress={() => void iii.nav.push('send')} />
          <IconButton
            testTag="all"
            icon="layers"
            label="All queues"
            visible={queues().length > 0}
            onPress={() => void iii.nav.push('all')}
          />
        </>
      }
    >
      <Show when={overview()} fallback={<Waiting />}>
        <Show when={queues().length} fallback={<NoneButInsiders />}>
          <Scroll testTag="needs" gap={24} padding={[16, 0, 32, 0]}>
            <Inset>
              <Stale />
              <Headline testTag="headline" text={headline()} />
              <For each={names()}>
                {(name, i) => (
                  <Show when={queueOf(name)}>
                    {(q: Accessor<Queue>) => (
                      <QueueCard queue={q()} ask={setAsk} above={names().slice(0, i()).join('\n')} />
                    )}
                  </Show>
                )}
              </For>
            </Inset>
            <Show when={queues().some((q) => waits(q, now()) || deadCount(q) === 0)}>
              <Rest />
            </Show>
            <Insiders />
          </Scroll>
        </Show>
      </Show>
      <PutBackSheet ask={ask()} onClose={() => setAsk(null)} />
    </Page>
  )
}
