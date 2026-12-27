/** What waits for the person, with the answers a touch away. */

import {
  Button,
  Card,
  Column,
  createMemo,
  defineWidget,
  For,
  Icon,
  type IconName,
  List,
  Row,
  Show,
  Spacer,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import { openTicket } from '../actions'
import { BETWEEN, lead, quickAnswers, sharesOf } from '../asks'
import { lasting } from '../format'
import type { Need } from '../overview'
import { nameOfPerson } from '../pieces'
import { needTitle } from '../progress'
import { asksFirst } from '../pulse'
import { now } from '../state'
import { answer, refused, said, sending } from '../waiting'
import { ABOUT, at, Frame, listOf, Say, useHome } from './frame'

const ACTS: Record<Need['kind'], { icon: IconName; act: string }> = {
  ask: { icon: 'hand', act: 'Answer it' },
  ready: { icon: 'circle-check', act: 'Check' },
  yours: { icon: 'flag', act: 'Open' },
}

const askingWords = (n: Need, today: number): string => {
  const { met, total } = n.ticket.criteria
  if (n.kind === 'ask') return `${nameOfPerson(n.who)}, ${n.ticket.key}`
  return `${needTitle(n, '', today)}${n.kind === 'ready' && total ? `, ${met} of ${total} met` : ''}`
}

/** The question and its answers, or what waits and the way to it; `lines`: what its title may take. */
function Waiting(props: { need: Need; today: number; lines: number; w: number; brief?: boolean; card?: boolean }) {
  const n = () => props.need
  const id = () => n().ask?.id ?? ''
  const told = () => said().get(id())
  const going = () => sending().get(id())
  const shares = createMemo(() => {
    const ask = n().ask
    const quick = !n().more && ask && quickAnswers(ask)
    return quick ? sharesOf(quick, props.w) : null
  })
  const options = () => (shares() && n().ask?.items[0].options) || []
  const send = (label: string) => {
    const ask = n().ask
    if (ask) void answer(ask, n().ticket.key, [{ header: ask.items[0].header, choice: label }], label)
  }
  const says = (): [string, Tone] =>
    told()
      ? [`You said ${told()}`, 'success']
      : refused().get(id())
        ? [refused().get(id()) as string, 'danger']
        : [askingWords(n(), props.today), n().kind === 'ask' ? 'muted' : 'attention']
  return (
    <>
      <Row gap={9} align="start">
        <Column padding={[2, 0]}>
          <Icon name={told() ? 'check' : ACTS[n().kind].icon} size={16} tone={told() ? 'success' : 'attention'} />
        </Column>
        <Column gap={0} weight={1}>
          <Text testTag="need" role="strong" maxLines={props.lines}>
            {lead(n().title).ask}
          </Text>
          <Text testTag="need-says" role="small" tone={says()[1]} maxLines={1} visible={!props.brief || !!told()}>
            {says()[0]}
          </Text>
        </Column>
      </Row>
      <Show when={!props.card}>
        <Spacer weight={1} />
      </Show>
      <Row testTag="answers" gap={BETWEEN} visible={!told()}>
        <For
          each={options()}
          fallback={
            <Button testTag="act" weight={1} small kind="soft" onPress={() => void openTicket(n().ticket.key)}>
              {ACTS[n().kind].act}
            </Button>
          }
        >
          {(o, i) => (
            <Button
              testTag={`answer-${i()}`}
              weight={shares()?.[i()] ?? 1}
              small
              kind={o.recommended ? 'primary' : 'soft'}
              loading={going() === o.label}
              enabled={!going()}
              onPress={() => send(o.label)}
            >
              {o.label}
            </Button>
          )}
        </For>
      </Row>
    </>
  )
}

/** Letters of the size a title has, in so many dp: enough to know whether it takes a second line. */
const linesOf = (text: string, w: number) => Math.ceil((text.length * 7.4) / Math.max(1, w))

function WaitsView() {
  const home = useHome()
  const needs = createMemo(() => asksFirst(home.seen.answer()?.for_you ?? []))
  const count = () => needs().length + (home.seen.answer()?.left_out.for_you ?? 0)
  const first = () => needs()[0]
  const today = () => home.seen.when().today
  const one = () => home.size() === 'M' && !!first()
  return (
    <Frame
      tag="waits"
      seen={home.seen}
      subtitle={home.size() === 'S' ? undefined : home.project()?.name}
      badge={home.size() !== 'S' && count() ? String(count()) : undefined}
      open={one() ? 'ticket' : undefined}
      to={one() ? { key: first().ticket.key } : at(home.id())}
    >
      {() => (
        <Show
          when={first()}
          fallback={<Say tag="nothing-waits" words="Nothing waits for you" icon="circle-check" tone="success" />}
        >
          <Show when={home.size() !== 'S'} fallback={<HowMany count={count()} first={first()} today={today()} />}>
            <Show
              when={home.size() === 'L'}
              fallback={
                <Waiting
                  need={first()}
                  today={today()}
                  lines={2}
                  w={home.w()}
                  brief={home.h() < 112 && linesOf(lead(first().title).ask, home.w() - 25) > 1}
                />
              }
            >
              <Column weight={1} gap={10}>
                <Card
                  testTag="first"
                  tone={first().kind === 'ask' ? 'attention' : 'default'}
                  gap={10}
                  padding={12}
                  onPress={() => void openTicket(first().ticket.key)}
                >
                  <Waiting need={first()} today={today()} lines={2} w={home.w() - 24} card />
                </Card>
                <Rest needs={needs().slice(1)} today={today()} />
                <Row visible={count() > 1}>
                  <Button
                    testTag="go-through"
                    weight={1}
                    small
                    kind="soft"
                    onPress={() => void openTicket(first().ticket.key)}
                  >
                    Go through them
                  </Button>
                </Row>
              </Column>
            </Show>
          </Show>
        </Show>
      )}
    </Frame>
  )
}

const HowMany = (props: { count: number; first: Need; today: number }) => (
  <Column weight={1} justify="spaceBetween">
    <Text testTag="how-many" role="display" size={36}>
      {String(props.count)}
    </Text>
    <Text testTag="the-first" role="small" tone="attention" maxLines={2}>
      {props.first.kind === 'ask'
        ? `The first is ${lasting(now() - props.first.at)} old`
        : needTitle(props.first, '', props.today)}
    </Text>
  </Column>
)

/** What else waits, a line each: as many as fit. */
function Rest(props: { needs: readonly Need[]; today: number }) {
  const rows = listOf(() =>
    props.needs.map((n) => ({
      key: `${n.ticket.key}:${n.kind}:${n.at}`,
      ticket: n.ticket.key,
      title: lead(n.title).ask,
      words: askingWords(n, props.today),
      icon: ACTS[n.kind].icon,
      act: n.kind === 'ask' ? 'Answer' : ACTS[n.kind].act,
    })),
  )
  return (
    <List
      testTag="rest"
      weight={1}
      fit
      source={rows}
      templates={[
        (r) => (
          <Row gap={9} padding={[5, 0]}>
            <Icon name={r.icon} size={16} tone="attention" />
            <Column gap={0} weight={1}>
              <Text role="small" tone="default" maxLines={1} text={r.title} />
              <Text role="small" tone="attention" maxLines={1} text={r.words} />
            </Column>
            <Button
              testTag="act"
              small
              kind="soft"
              text={r.act}
              onPress={(row: { ticket: string }) => void openTicket(row.ticket)}
            />
          </Row>
        ),
      ]}
    />
  )
}

export const waits = defineWidget({
  title: 'Waits for you',
  icon: 'hand',
  blurb: 'Questions your agents ask, with the answers a touch away, and tickets ready to check or due soon.',
  sizes: ['S', 'M', 'L'],
  size: 'M',
  params: ABOUT,
  view: WaitsView,
})
