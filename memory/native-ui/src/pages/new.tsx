/**
 * Something to remember (M13): one sentence, whether it takes the place of
 * one it knows, and how it is told. A sheet over the page it was opened from.
 */

import {
  Badge,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Diff,
  Divider,
  For,
  Icon,
  type JsonObject,
  Page,
  Row,
  Segmented,
  Show,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { remember, type Saved, undo } from '../actions'
import type { Memory } from '../model/api'
import { closest, heard, keywords, namesWork, spoken, WEEK } from '../model/words'
import { memories, moment, place, places, ready, settings } from '../store'
import { Body, Busy, Heading, Measure, Notice, Telling, Waiting } from '../ui'

const IDEAS = [
  'The office is closed from 24 December to 2 January.',
  'Never put a customer’s name in a test.',
  'I like short answers, with the command first.',
]

/** The worker keeps one of 3 to 2,000 characters. */
const LEAST = 3
const MOST = 2000

export function NewPage(props: { params: JsonObject }) {
  const page = usePage()
  const [text, setText] = createSignal(typeof props.params.text === 'string' ? props.params.text : '')
  const [chosen, setChosen] = createSignal(typeof props.params.bank === 'string' ? props.params.bank : null)
  const [pinned, setPinned] = createSignal(false)
  const [week, setWeek] = createSignal(false)
  const [replace, setReplace] = createSignal(false)
  const [saved, setSaved] = createSignal<(Saved & { old: Memory | null }) | null>(null)

  const words = () => text().trim()
  const full = () => words().length >= LEAST
  // The place it was opened from, when it is there; else about the person.
  const bank = () => (chosen() && places().some((p) => p.bank === chosen()) ? (chosen() as string) : settings().main)
  const known = createMemo(() => (full() ? closest(words(), memories()) : null))
  const until = () => (!pinned() && (week() || namesWork(words())) ? moment().now + WEEK : null)
  const write = (to: string) => {
    setText(to)
    setReplace(false)
  }
  const save = async () => {
    const old = replace() ? known() : null
    const done = await remember(words(), { pinned: pinned(), bank: bank(), week: week() }, settings().main, old)
    if (done) setSaved({ ...done, old })
  }
  const again = () => {
    setSaved(null)
    write('')
    setPinned(false)
    setWeek(false)
  }

  return (
    <Page
      testTag="new-page"
      title="Tell it something"
      top={<Notice />}
      bottom={
        <Measure>
          <Row gap={8} padding={[10, 16]} visible={ready()}>
            <Show
              when={saved()}
              fallback={
                <Busy
                  testTag="remember"
                  kind="primary"
                  large
                  weight={1}
                  enabled={full() && words().length <= MOST}
                  act={save}
                >
                  Remember it
                </Busy>
              }
            >
              {(done) => (
                <>
                  <Busy
                    testTag="undo"
                    kind="outline"
                    large
                    weight={1}
                    act={async () => {
                      if (await undo(done().changes)) setSaved(null)
                    }}
                  >
                    Undo
                  </Busy>
                  <Button testTag="another" kind="outline" weight={1} onPress={again}>
                    Another one
                  </Button>
                  <Button testTag="done" kind="primary" weight={1} onPress={() => page.pop()}>
                    Done
                  </Button>
                </>
              )}
            </Show>
          </Row>
        </Measure>
      }
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Show
          when={saved()}
          fallback={
            <Body testTag="writing">
              <Column gap={8} padding={[20, 16, 0, 16]}>
                <TextField
                  testTag="text"
                  role="display"
                  lines={2}
                  autofocus
                  value={text()}
                  onChange={write}
                  placeholder="Say it in one sentence"
                  error={words().length > MOST ? 'That is a page. Say it in a sentence or two.' : null}
                />
                <Column visible={!full()} testTag="ideas">
                  <For each={IDEAS}>{(idea, i) => <Idea index={i()} text={idea} pick={write} />}</For>
                </Column>
              </Column>
              <Show when={known()}>{(old) => <Knows memory={old()} replace={replace()} onReplace={setReplace} />}</Show>
              <Show when={full()}>
                <Column gap={10} padding={[22, 16, 0, 16]}>
                  <Heading text="How to tell it" />
                  <Telling
                    how={{ pinned: pinned(), bank: bank(), until: until(), names: namesWork(words()) }}
                    onWhen={setPinned}
                    onWhere={setChosen}
                    onEnd={setWeek}
                  />
                </Column>
                <Keywords text={words()} pinned={pinned()} />
              </Show>
              <Column height={20} />
            </Body>
          }
        >
          {(done) => <Done saved={done()} />}
        </Show>
      </Show>
    </Page>
  )
}

function Idea(props: { index: number; text: string; pick: (text: string) => void }) {
  const pick = () => props.pick(props.text)
  return (
    <Column>
      <Row gap={12} align="center" padding={[12, 0]}>
        <Text testTag={`idea:${props.index}`} weight={1} tone="muted" onPress={pick}>
          {props.text}
        </Text>
        <Icon name="corner-left-up" />
      </Row>
      <Divider />
    </Column>
  )
}

/** The closest thing it knows, and what the new one is to it. */
function Knows(props: { memory: Memory; replace: boolean; onReplace: (on: boolean) => void }) {
  return (
    <Column padding={[16, 16, 0, 16]}>
      <Card tone="warning" gap={10} testTag="knows">
        <Text role="micro" tone="warning">
          IT ALREADY KNOWS
        </Text>
        <Text role="large">{props.memory.text}</Text>
        <Text role="small" tone="muted">
          {`${place(props.memory.bank).name} · ${heard(props.memory, moment())}`}
        </Text>
        <Segmented
          testTag="keep"
          options={['Both are true', 'Replace that one']}
          selected={props.replace ? 1 : 0}
          onSelect={(i: number) => props.onReplace(i === 1)}
        />
      </Card>
    </Column>
  )
}

/** The words that will bring it up. */
function Keywords(props: { text: string; pinned: boolean }) {
  const words = () => spoken(keywords(props.text)).slice(0, 8)
  return (
    <Column gap={12} padding={[22, 16, 0, 16]} visible={!props.pinned && words().length > 0} testTag="keywords">
      <Heading text="It comes up when you say" aside={words().length > 1 ? 'Two of these' : null} />
      <Row gap={6} wrap>
        <For each={words()}>{(w) => <Badge>{w}</Badge>}</For>
      </Row>
    </Column>
  )
}

function Done(props: { saved: Saved & { old: Memory | null } }) {
  const m = () => props.saved.memory
  const known = () => props.saved.known
  return (
    <Body testTag="saved">
      <Column gap={14} padding={[28, 16]}>
        <Row gap={8} align="center">
          <Icon name="circle-check" size={20} tone="success" />
          <Text role="strong" tone="success">
            {known() ? 'It knew that. It counts as said again' : 'It will remember'}
          </Text>
        </Row>
        <Text testTag="saved-text" role="display">
          {m().text}
        </Text>
        <Text role="small" tone="muted">
          {`Told ${m().pinned ? 'in every chat' : 'when it comes up'} in ${place(m().bank).where}`}
        </Text>
        <Show when={props.saved.old}>
          {(old) => <Diff testTag="replaced" kind="words" before={old().text} after={m().text} />}
        </Show>
      </Column>
    </Body>
  )
}
