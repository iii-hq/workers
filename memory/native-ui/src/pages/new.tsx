/**
 * Something to remember (M13): one sentence, whether it takes the place of
 * one it knows, and how it is told. A sheet over the page it was opened from.
 */

import {
  Badge,
  Button,
  Card,
  Column,
  createEffect,
  createSignal,
  Diff,
  Divider,
  For,
  Icon,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Segmented,
  Show,
  Text,
  TextField,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { remember, replaced, type Saved, undo } from '../actions'
import type { Memory } from '../model/api'
import {
  closest,
  ends,
  heard,
  keywords,
  namesWork,
  spoken,
  TOO_LONG,
  tooLong,
  tooShort,
  untilOf,
  WEEK,
} from '../model/words'
import { memories, memory, moment, place, places, ready, settings } from '../store'
import { Body, Busy, Heading, Measure, Notice, Telling, Waiting } from '../ui'

const IDEAS = [
  'The office is closed from 24 December to 2 January.',
  'Never put a customer’s name in a test.',
  'I like short answers, with the command first.',
]

/** The typing rests this long before what it knows is looked through. */
const REST = 120

/** The closest thing it knows to what is typed; while it is looked for, the one of before. */
function useClosest(words: () => string): () => Memory | null {
  const [found, setFound] = createSignal<Memory | null>(null)
  createEffect(() => {
    if (tooShort(words())) {
      setFound(null)
      return
    }
    const search = closest(words(), memories())
    const step = () => {
      const { done, value } = search.next()
      if (done) setFound(value)
      else next = setTimeout(step, 0)
    }
    let next = setTimeout(step, REST)
    onCleanup(() => clearTimeout(next))
  })
  return found
}

export function NewPage(props: { params: JsonObject }) {
  const page = usePage()
  const [text, setText] = createSignal(typeof props.params.text === 'string' ? props.params.text : '')
  const [chosen, setChosen] = createSignal(typeof props.params.bank === 'string' ? props.params.bank : null)
  const [pinned, setPinned] = createSignal(false)
  const [week, setWeek] = createSignal(false)
  /** The one the new words take the place of, as it was when that was chosen. */
  const [instead, setInstead] = createSignal<Memory | null>(null)
  const [saved, setSaved] = createSignal<Saved | null>(null)

  const words = () => text().trim()
  const full = () => !tooShort(words())
  // The place it was opened from, when it is there; else about the person.
  const bank = () => (chosen() && places().some((p) => p.bank === chosen()) ? (chosen() as string) : settings().main)
  const known = useClosest(words)
  // Another one, or other words: that is not what was chosen.
  createEffect(() => {
    const now = known()
    const then = untrack(instead)
    if (then && (now?.key !== then.key || now.revision !== then.revision)) setInstead(null)
  })
  const until = () => (!pinned() && (week() || namesWork(words())) ? moment().now + WEEK : null)
  const save = async () => {
    const how = { pinned: pinned(), bank: bank(), week: week() }
    const done = await remember(words(), how, settings().main, instead())
    if (done) setSaved(done)
  }
  const again = () => {
    setSaved(null)
    setText('')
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
                  enabled={full() && !tooLong(words())}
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
                  onChange={setText}
                  placeholder="Say it in one sentence"
                  error={tooLong(words()) ? TOO_LONG : null}
                />
                <Column visible={!full()} testTag="ideas">
                  <For each={IDEAS}>{(idea, i) => <Idea index={i()} text={idea} pick={setText} />}</For>
                </Column>
              </Column>
              <Show when={known()}>
                {(old) => (
                  <Knows
                    memory={old()}
                    replace={instead() !== null}
                    onReplace={(on) => setInstead(on ? old() : null)}
                  />
                )}
              </Show>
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
          {(done) => <Done saved={done()} onSaved={setSaved} />}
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

function Done(props: { saved: Saved; onSaved: (saved: Saved) => void }) {
  const m = () => props.saved.memory
  const known = () => props.saved.known
  /** What was to be replaced, as it is now. */
  const left = () => (props.saved.left ? memory(props.saved.left.key) : null)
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
          {[
            `Told ${m().pinned ? 'in every chat' : 'when it comes up'} in ${place(m().bank).where}`,
            ends(untilOf(m()), moment()),
          ]
            .filter(Boolean)
            .join(', ')}
        </Text>
        <Show when={left()}>
          {(old) => (
            <Card tone="warning" gap={10} testTag="both">
              <Text role="micro" tone="warning">
                IT IS STILL TOLD TOO
              </Text>
              <Text role="large">{old().text}</Text>
              <Row gap={8} align="center">
                <Text role="small" tone="muted" weight={1}>
                  It could not be replaced.
                </Text>
                <Busy
                  testTag="replace"
                  kind="outline"
                  act={async () => props.onSaved(await replaced(props.saved, old()))}
                >
                  Replace it now
                </Busy>
              </Row>
            </Card>
          )}
        </Show>
        <Show when={props.saved.old}>
          {(old) => <Diff testTag="replaced" kind="words" before={old().text} after={m().text} />}
        </Show>
      </Column>
    </Body>
  )
}
