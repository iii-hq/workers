/** Every message that gave up in a queue: by kind, one that is odd, and what to do with some or all of them. */

import {
  Button,
  Card,
  Checkbox,
  Chip,
  Column,
  createEffect,
  createList,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  Icon,
  IconButton,
  iii,
  itemHandler,
  type JsonObject,
  List,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { putBackAll, throwAway, wentOf } from '../actions'
import { useAim } from '../aim'
import { MostSaid } from '../many'
import { hueOf, isExpired, reasonKey, titleText, underText } from '../model/letters'
import { waits } from '../model/pace'
import { count, grouped, plural } from '../model/time'
import { type Picking, usePicking } from '../picking'
import {
  allRead,
  clock,
  deadCount,
  deadOf,
  isActing,
  lettersOf,
  now,
  overview,
  queueOf,
  readingOf,
  useLetters,
} from '../store'
import { type Ask, Inset, isWide, NoneRead, NoQueue, PutBackSheet, SIDE, Stale, Waiting } from '../ui'
import { TriagePage } from './triage'

export function GaveUpPage(props: { params: JsonObject }) {
  return (
    <Show when={isWide()} fallback={<Letters params={props.params} />}>
      <TriagePage params={props.params} />
    </Show>
  )
}

interface Line {
  id: string
  at: number | null
  hue: Hue
  title: string
  under: string
  picked: boolean
}

function Letters(props: { params: JsonObject }) {
  const name = String(props.params.queue ?? '')
  const queue = () => queueOf(name)
  useLetters(() => [name])
  const p = usePicking(() => name, typeof props.params.kind === 'string' ? props.params.kind : null)
  const [finding, setFinding] = createSignal(false)
  const [ask, setAsk] = createSignal<Ask | null>(null)
  const aim = useAim(p.target, p.by)
  const free = () => iii.env.online && !isActing(name)
  const total = () => {
    const q = queue()
    return q ? deadCount(q) : 0
  }
  const source = createList<Line>({ key: 'id' })
  createEffect(() => {
    source.set(
      p.shown().map((l) => ({
        id: l.id,
        at: l.sentAt,
        hue: hueOf(l, p.reading()),
        title: titleText(l, p.reading()),
        under: underText(l, p.reading(), clock(), now()),
        picked: p.picked().has(l.id),
      })),
    )
  })
  const open = (id: string) => void iii.nav.push('message', { queue: name, id })
  const odd = () => [...p.reading().odd]
  const all = () => p.shown().length === lettersOf(name).length && !p.chosen().length
  const partly = () => {
    const q = queue()
    return !!q && !allRead(q)
  }
  const goBack = () => {
    if (all() && partly()) void putBackAll(name, total())
    else setAsk({ queue: name, ...aim() })
  }
  const backText = () => `Put back ${grouped(all() && partly() ? total() : p.target().length)}`
  const expiredKind = () => {
    const letters = p.shown()
    return p.kind() !== null && letters.length > 0 && letters.every((l) => isExpired(l, p.reading(), now()))
  }
  const find = () => {
    if (finding()) p.setText('')
    setFinding(!finding())
  }
  return (
    <Page
      title="Gave up"
      subtitle={`${name} · ${count(total(), 'message')}`}
      actions={
        <IconButton
          testTag="search"
          icon={finding() ? 'x' : 'search'}
          label={finding() ? 'Close the search' : 'Search'}
          visible={total() > 0}
          onPress={find}
        />
      }
      bottom={
        <Row gap={8} padding={[8, 16]} visible={p.target().length > 0}>
          <Button
            testTag="throw"
            kind="outline"
            enabled={free()}
            onPress={() => {
              const { letters, came } = aim()
              void throwAway(name, letters, { name: letters[0] && titleText(letters[0], p.reading()), came })
            }}
          >
            {`Throw away ${grouped(p.target().length)}`}
          </Button>
          <Button testTag="put-back" kind="primary" weight={1} enabled={free()} onPress={goBack}>
            {backText()}
          </Button>
        </Row>
      }
    >
      <Show when={queue() || !overview()} fallback={<NoQueue name={name} />}>
        <Show when={deadOf(name) || (overview() && total() === 0)} fallback={<Waiting />}>
          <Show when={finding()}>
            <Row padding={[8, 16, 0, 16]}>
              <TextField
                testTag="search-field"
                weight={1}
                autofocus
                clearable
                autocorrect={false}
                leadingIcon="search"
                placeholder="Anything inside"
                value={p.text()}
                onChange={p.setText}
              />
            </Row>
          </Show>
          <List
            testTag="letters"
            weight={1}
            dividers
            source={source}
            templates={[
              (row) => (
                <ListRow
                  time={row.at}
                  hue={row.hue}
                  title={row.title}
                  subtitle={row.under}
                  onPress={(l: Line) => open(l.id)}
                  trailing={
                    <Checkbox
                      checked={row.picked}
                      onChange={itemHandler((l: Line, on: boolean) => p.toggle(l.id, on))}
                    />
                  }
                />
              ),
            ]}
            header={
              <Column gap={12} padding={[12, 0, 8, 0]}>
                <Stale inset />
                <Kinds picking={p} />
                <Reasons queue={name} picking={p} />
                <Show when={p.kind() === null && p.reason() === null && !p.text() && odd().length > 0}>
                  <Inset>
                    <OddCard queue={name} odd={odd()} count={p.reading().count} open={open} />
                  </Inset>
                </Show>
                <Show when={expiredKind()}>
                  <Inset>
                    <Card gap={4} tone="attention" testTag="all-expired">
                      <Text role="strong">{`All ${p.shown().length} have expired`}</Text>
                      <Text tone="secondary">{`Their ${p.reading().expires} is past: what they say may not work any more.`}</Text>
                    </Card>
                  </Inset>
                </Show>
                <Row gap={12} align="center" padding={[0, 4, 0, SIDE]} visible={p.shown().length > 0}>
                  <Text role="micro" tone="muted" weight={1} testTag="order">
                    {p.chosen().length ? `${p.chosen().length} PICKED` : 'SENT, OLDEST FIRST'}
                  </Text>
                  <Button
                    testTag="pick-all"
                    small
                    kind="ghost"
                    onPress={() => p.setPicked(new Set<string>(p.chosen().length ? [] : p.shown().map((l) => l.id)))}
                  >
                    {p.chosen().length ? 'Pick none' : 'Pick all'}
                  </Button>
                </Row>
              </Column>
            }
            empty={
              <Show
                when={lettersOf(name).length === 0}
                fallback={
                  <EmptyState
                    testTag="nothing-found"
                    icon="search"
                    title="Nothing matches"
                    description="The search looks at everything inside each message."
                  />
                }
              >
                <Empty queue={name} />
              </Show>
            }
            footer={
              <Text role="small" tone="muted" padding={[12, 16]} visible={partly()} testTag="partly">
                {`These are the first ${lettersOf(name).length} of ${grouped(total())}. The others show as these leave.`}
              </Text>
            }
          />
        </Show>
      </Show>
      <PutBackSheet
        ask={ask()}
        onClose={() => {
          setAsk(null)
          p.setPicked(new Set<string>())
        }}
      />
    </Page>
  )
}

/** A chip for each kind of message, the ones past their time among them. */
function Kinds(props: { picking: Picking }) {
  const p = () => props.picking
  const kinds = () => p().reading().kinds
  return (
    <Scroll axis="horizontal" gap={8} padding={[0, SIDE]} visible={kinds().length > 1} testTag="kinds">
      <Chip testTag="kind-all" selected={p().kind() === null} onPress={() => p().setKind(null)}>
        {`All ${p().reading().count}`}
      </Chip>
      <For each={kinds()}>
        {(k) => (
          <Chip
            testTag={`kind-${k.value}`}
            hue={k.hue}
            selected={p().kind() === k.value}
            onPress={() => p().setKind(p().kind() === k.value ? null : k.value)}
          >
            {`${k.value} ${k.count}`}
          </Chip>
        )}
      </For>
    </Scroll>
  )
}

/** What they said as they gave up: a line when they all say the same, else a row for each answer, which filters. */
export function Reasons(props: { queue: string; picking: Picking }) {
  const p = () => props.picking
  const SHOWN = 3
  /** The answer of the odd one has its own card. */
  const reasons = () => {
    const { odd } = p().reading()
    const alone = new Set(
      lettersOf(props.queue)
        .filter((l) => odd.has(l.id))
        .map(reasonKey),
    )
    return p()
      .reading()
      .reasons.filter((r) => r.count > 1 || !alone.has(r.key))
  }
  return (
    <Show when={reasons().length > 1} fallback={<MostSaid queue={props.queue} inset />}>
      <Column testTag="reasons">
        <Row gap={12} padding={[0, SIDE, 4, SIDE]}>
          <Text role="micro" tone="muted" weight={1}>
            WHY
          </Text>
          <Text
            role="small"
            tone="muted"
            visible={p().reason() !== null}
            testTag="reason-off"
            onPress={() => p().setReason(null)}
          >
            Show all
          </Text>
        </Row>
        <For each={reasons().slice(0, SHOWN)}>
          {(r, i) => (
            <>
              <ListRow
                testTag={`reason-${i()}`}
                title={r.text}
                selected={p().reason() === r.key}
                onPress={() => p().setReason(p().reason() === r.key ? null : r.key)}
                trailing={
                  <Text role="code" tone="muted">
                    {grouped(r.count)}
                  </Text>
                }
              />
              <Divider />
            </>
          )}
        </For>
        <Text role="small" tone="muted" padding={[8, SIDE, 0, SIDE]} visible={reasons().length > SHOWN}>
          {`and ${count(reasons().length - SHOWN, 'other answer')}`}
        </Text>
      </Column>
    </Show>
  )
}

export function OddCard(props: {
  queue: string
  odd: readonly (readonly [id: string, why: { field: string; says: string }])[]
  count: number
  open: (id: string) => void
}) {
  const first = () => props.odd[0]
  const says = () => {
    const [id, why] = first()
    const letter = lettersOf(props.queue).find((l) => l.id === id)
    const reading = readingOf(props.queue)
    if (!letter) return ''
    // Its name is the field that is wrong: the name says it by itself.
    return `${why.field === reading.title && why.says !== 'is empty' ? titleText(letter, reading) : why.field} ${why.says}`
  }
  const n = () => props.odd.length
  return (
    <Card tone="attention" testTag="odd" onPress={() => props.open(first()[0])}>
      <Row gap={12} align="center">
        <Column gap={2} weight={1}>
          <Text role="strong">
            {`${n() === 1 ? 'One' : n()} ${plural(n(), 'is', 'are')} not like the other ${props.count - n()}`}
          </Text>
          <Text tone="secondary" maxLines={2}>
            {says()}
          </Text>
        </Column>
        <Icon name="chevron-right" size={16} tone="muted" />
      </Row>
    </Card>
  )
}

export function Empty(props: { queue: string }) {
  const said = () => {
    const went = wentOf(props.queue)
    if (!went) return `None of what gave up in ${props.queue} is left.`
    return [
      went.back ? `${grouped(went.back)} went back` : '',
      went.thrown ? `${grouped(went.thrown)} thrown away` : '',
    ]
      .filter(Boolean)
      .join(', ')
      .concat('.')
  }
  const moving = () => {
    const q = queueOf(props.queue)
    return !!q && waits(q, now())
  }
  return (
    <NoneRead queue={props.queue}>
      <EmptyState
        testTag="none-left"
        icon="circle-check"
        title="Nothing is left here"
        description={said()}
        actions={
          <Button testTag="see-queue" small onPress={() => void iii.nav.push('queue', { queue: props.queue })}>
            {moving() ? `See ${props.queue} move` : `See ${props.queue}`}
          </Button>
        }
      />
    </NoneRead>
  )
}
