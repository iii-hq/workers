/**
 * A question on its ticket, answered in place: each option with its own
 * words, the agent's advice marked, words of the person's own where the agent
 * takes them. One question is answered by one touch; several are chosen, then
 * sent together. When it is over (answered elsewhere, taken back) its place
 * says how.
 */

import {
  Button,
  Card,
  Checkbox,
  Column,
  createSignal,
  For,
  Icon,
  IconButton,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import type { AskItem, AskOption } from '../api'
import { EMPTY_PICK, isAnswered, lead } from '../asks'
import type { Desk, Question } from '../desk'
import { plural } from '../format'
import { Ago, isRoomy } from '../ui'
import { refused, sending, WRITE_TO_IT } from '../waiting'

export function QuestionCard(props: { question: Question; desk: Desk }) {
  const ask = () => props.question.ask
  const going = () => sending().get(ask().id)
  const single = () => ask().items.length === 1 && !ask().items[0].multi
  const answered = () => ask().items.filter((_, i) => isAnswered(props.desk.picksOf(ask())[i])).length
  /** The questions answered in the person's own words; one without options has no other way. */
  const [written, setWritten] = createSignal<readonly number[]>([])
  const writing = (i: number) =>
    !ask().items[i].options.length || written().includes(i) || !!props.desk.picksOf(ask())[i]?.other
  const write = (i: number) => setWritten([...written(), i])

  return (
    <Show
      when={props.question.ended === null}
      fallback={
        <Card testTag="question-over" gap={4}>
          <Text role="small" tone="muted">
            {lead(ask().items[0].question).ask}
          </Text>
          <Text testTag="ended" role="strong">
            {props.question.ended}
          </Text>
          <Text testTag="unheard" role="small" tone="secondary" visible={props.question.unheard}>
            {WRITE_TO_IT}
          </Text>
          <Show when={props.question.kept}>
            <Text testTag="kept" role="small" tone="secondary" padding={[6, 0, 0, 0]}>
              {`You were writing: ${props.question.kept}`}
            </Text>
            <Row>
              <Button testTag="keep-words" small kind="outline" onPress={() => props.desk.keepWords(props.question)}>
                Move it to the comment
              </Button>
            </Row>
          </Show>
        </Card>
      }
    >
      <Card testTag="question" tone="attention" gap={12} padding={16}>
        <Row gap={6}>
          <Icon name="hand" size={16} tone="attention" />
          <Text role="small" tone="secondary" maxLines={1} weight={1}>
            {`${props.question.who} asks`}
          </Text>
          <Ago at={ask().asked_at || null} visible={ask().asked_at > 0} />
        </Row>
        <For each={ask().items}>
          {(item, i) => (
            <Asked
              item={item}
              why={i() === ask().items.length - 1 ? ask().why : ''}
              index={i()}
              single={single()}
              writing={writing(i())}
              onWrite={() => write(i())}
              question={props.question}
              desk={props.desk}
            />
          )}
        </For>
        <Show when={refused().get(ask().id)}>
          {(why: () => string) => (
            <Text testTag="refused" role="small" tone="danger">
              {why()}
            </Text>
          )}
        </Show>
        {/* With the largest letters they don't fit side by side. */}
        <Row gap={8} wrap>
          <Show when={!single()}>
            <Button
              testTag="send-answers"
              small
              kind="primary"
              loading={!!going()}
              enabled={answered() > 0 && !going()}
              onPress={() => void props.desk.sendPicks(ask())}
            >
              {answered() < ask().items.length && answered() > 0
                ? `Send ${plural(answered(), 'answer')}, skip the rest`
                : ask().items.length > 1
                  ? 'Send the answers'
                  : 'Send the answer'}
            </Button>
          </Show>
          <Show when={single() && ask().items[0].free && !writing(0)}>
            <OwnWords index={0} onPress={() => write(0)} />
          </Show>
          <Button
            testTag="let-decide"
            small
            kind="ghost"
            enabled={!going()}
            onPress={() => void props.desk.letDecide(ask())}
          >
            Let it decide
          </Button>
        </Row>
      </Card>
    </Show>
  )
}

const OwnWords = (props: { index: number; onPress: () => void }) => (
  <Button testTag={`own-${props.index}`} small kind="ghost" icon="pencil" onPress={props.onPress}>
    In your own words
  </Button>
)

function Asked(props: {
  item: AskItem
  why: string
  index: number
  single: boolean
  writing: boolean
  onWrite: () => void
  question: Question
  desk: Desk
}) {
  const ask = () => props.question.ask
  const pick = () => props.desk.picksOf(ask())[props.index] ?? EMPTY_PICK
  const going = () => sending().get(ask().id)
  const words = () => lead(props.item.question)

  const choose = (option: AskOption) => {
    if (going()) return
    if (props.single) return void props.desk.answerWith(ask(), props.index, { options: [option.label], other: '' })
    const on = pick().options.includes(option.label)
    if (props.item.multi)
      props.desk.setPick(ask(), props.index, {
        options: on ? pick().options.filter((o) => o !== option.label) : [...pick().options, option.label],
      })
    // One choice, or words: never both.
    else props.desk.setPick(ask(), props.index, { options: on ? [] : [option.label], other: '' })
  }
  const own = () => {
    if (pick().other.trim()) void props.desk.answerWith(ask(), props.index, { options: [], other: pick().other })
  }

  return (
    <Column gap={10}>
      <Column gap={4}>
        <Text testTag="asked" role="heading">
          {words().ask}
        </Text>
        <Text role="body" tone="secondary" visible={!!words().more}>
          {words().more}
        </Text>
        <Text role="body" tone="secondary" visible={!!props.why}>
          {props.why}
        </Text>
      </Column>
      <Column gap={8}>
        <For each={props.item.options}>
          {(option, i) => (
            <Option
              testTag={`option-${props.index}-${i()}`}
              option={option}
              // Several are chosen before they go: the mark says which.
              chosen={!props.single && pick().options.includes(option.label)}
              pick={props.single ? '' : props.item.multi ? 'many' : 'one'}
              going={props.single && going() === option.label}
              onPress={() => choose(option)}
            />
          )}
        </For>
      </Column>
      <Show when={props.item.free}>
        <Show
          when={props.writing}
          fallback={
            <Show when={!props.single}>
              <Row>
                <OwnWords index={props.index} onPress={props.onWrite} />
              </Row>
            </Show>
          }
        >
          <Row gap={8}>
            <TextField
              testTag={`own-words-${props.index}`}
              weight={1}
              lines={2}
              value={pick().other}
              autofocus={props.item.options.length > 0}
              placeholder="In your own words"
              onChange={(other: string) =>
                props.desk.setPick(ask(), props.index, props.item.multi ? { other } : { options: [], other })
              }
            />
            <Show when={props.single}>
              <IconButton
                testTag="send-words"
                icon="send"
                label="Answer"
                tone="accent"
                enabled={!!pick().other.trim() && !going()}
                onPress={own}
              />
            </Show>
          </Row>
        </Show>
      </Show>
    </Column>
  )
}

/** An option with what the agent says of it. Its advice says so, with a border of its own (a Card has no filled look). */
function Option(props: {
  testTag: string
  option: AskOption
  chosen: boolean
  /** How it is chosen before the answers go together; empty when a touch answers. */
  pick: '' | 'one' | 'many'
  going: boolean
  onPress: () => void
}) {
  const told = () =>
    props.option.recommended
      ? props.option.description
        ? `Its advice: ${props.option.description}`
        : 'Its advice'
      : props.option.description
  return (
    <Card
      testTag={props.testTag}
      padding={[12, 14]}
      tone={props.option.recommended ? 'accent' : 'default'}
      selected={props.chosen}
      onPress={props.onPress}
    >
      <Row gap={12}>
        <Show when={props.pick === 'one'}>
          <Icon name={props.chosen ? 'circle-check' : 'circle'} size={18} tone={props.chosen ? 'accent' : 'muted'} />
        </Show>
        <Show when={props.pick === 'many'}>
          {/* Not an icon: the hosts draw `square` filled, which reads as chosen. */}
          <Checkbox text="" a11yLabel={props.option.label} checked={props.chosen} onChange={() => props.onPress()} />
        </Show>
        <Show
          when={isRoomy()}
          fallback={
            <Column gap={2} weight={1}>
              <Text role="strong">{props.option.label}</Text>
              <Text role="small" tone="secondary" visible={!!told()}>
                {told()}
              </Text>
            </Column>
          }
        >
          <Text role="strong" width={told() ? 150 : undefined} weight={told() ? undefined : 1}>
            {props.option.label}
          </Text>
          <Text role="small" tone="secondary" weight={1} visible={!!told()}>
            {told()}
          </Text>
        </Show>
        <Show when={props.going}>
          <Spinner size={16} />
        </Show>
      </Row>
    </Card>
  )
}
