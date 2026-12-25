/**
 * Something to remember (M13): one sentence, whether it takes the place of
 * one it knows, and how it is told. A sheet over the page it was opened from.
 */

import {
  Badge,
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
import { forWeek, remember, replaced, type Saved, sayAgain, undo } from '../actions'
import { useHand } from '../hand'
import type { Memory } from '../model/api'
import {
  closest,
  ends,
  heard,
  keywords,
  namesWork,
  sameWords,
  spoken,
  TOO_LONG,
  tooLong,
  tooShort,
  untilOf,
  WEEK,
} from '../model/words'
import { bySlices } from '../slices'
import { mark, memories, memory, moment, place, places, ready, settings } from '../store'
import { Body, Busy, Heading, Measure, Notice, Telling, Waiting } from '../ui'

const IDEAS = [
  'The office is closed from 24 December to 2 January.',
  'Never put a customer’s name in a test.',
  'I like short answers, with the command first.',
]

/** The typing rests this long before what it knows is looked through. */
const REST = 120

/**
 * The closest thing it knows to what is typed; while it is looked for, the one
 * of before. What others tell it meanwhile does not take its place: only what
 * the person types does, or that one saying something else.
 */
function useClosest(words: () => string, bank: () => string, first: Memory | null): () => Memory | null {
  const [found, setFound] = createSignal(first)
  let looked = ''
  createEffect(() => {
    const [text, known] = [words(), memories()]
    if (tooShort(text)) {
      setFound(null)
      return
    }
    const before = untrack(found)
    const now = before && memory(before.key)
    const typed = `${bank()} ${text}`
    if (typed === looked && now?.text === before?.text) {
      setFound(now)
      if (now) return
    }
    let drop = () => {}
    const rest = setTimeout(() => {
      drop = bySlices(
        closest(text, known, bank()),
        (m, done) => {
          if (!done) return
          looked = typed
          setFound(m ?? null)
        },
        true,
      )
    }, REST)
    onCleanup(() => {
      clearTimeout(rest)
      drop()
    })
  })
  return found
}

/** What was written, or picked, and not remembered: the sheet opens on it again, while the app runs. */
interface Begun {
  text: string
  /** What the person chose of how it is told; null: nothing. */
  bank: string | null
  pins: boolean | null
  weeks: boolean | null
  /** The one it takes the place of. */
  instead: Memory | null
}
let begun: Begun | null = null

export function NewPage(props: { params: JsonObject }) {
  const page = usePage()
  const had = begun
  const given = typeof props.params.text === 'string' ? props.params.text : ''
  const [text, setText] = createSignal(had?.text ?? given)
  const [chosen, setChosen] = createSignal(had?.bank ?? null)
  /** What the person chose; null: nothing, and it is told as what it knows is, or as any new one. */
  const [pins, setPins] = createSignal<boolean | null>(had?.pins ?? null)
  const [weeks, setWeeks] = createSignal<boolean | null>(had?.weeks ?? null)
  /** The one the new words take the place of, as it was when that was chosen. */
  const [instead, setInstead] = createSignal(had?.instead ?? null)
  /** Why that is asked again ('': it is not), and how many times it was. */
  const [undone, setUndone] = createSignal({ why: '', times: 0 })
  const [saved, setSaved] = createSignal<Saved | null>(null)

  const words = () => text().trim()
  const full = () => !tooShort(words())
  // The place chosen, or the one it was opened from, when it is there; else about the person.
  const bank = () => {
    const at = chosen() ?? props.params.bank
    return places().find((p) => p.bank === at)?.bank ?? settings().main
  }
  const known = useClosest(words, bank, untrack(instead))
  /** It knows these very words: they are not kept twice, but said again. */
  const same = () => {
    const m = known()
    return m && m.bank === bank() && sameWords(m.text, words()) ? m : null
  }
  const pinned = () => pins() ?? same()?.pinned ?? false
  const week = () => weeks() ?? (same() !== null && forWeek(same() as Memory))
  // Another one, or other words: that is not what was chosen. Its count, its label or its pin are not its words.
  createEffect(() => {
    const now = known()
    const then = untrack(instead)
    if (!then) return
    if (now?.key === then.key && now.text === then.text) return void setInstead(now)
    setInstead(null)
    const is = untrack(() => memory(then.key))
    // Neither: the person typed something else, which is closer to another one.
    const what = !is
      ? 'is not told any more'
      : is.text !== then.text
        ? 'says something else now'
        : is.key !== then.key
          ? 'is told in another place now'
          : ''
    if (!what) return
    const why = now?.key === is?.key ? `It ${what}. Choose again.` : `The one you chose ${what}. This is another.`
    setUndone(({ times }) => ({ why, times: times + 1 }))
  })
  const choose = (m: Memory | null) => {
    setUndone(({ times }) => ({ why: '', times }))
    setInstead(m)
  }
  createEffect(() => {
    const now = { text: text(), bank: chosen(), pins: pins(), weeks: weeks(), instead: instead() }
    begun = saved() || !words() || words() === given.trim() ? null : now
  })
  const until = () => (!pinned() && (week() || namesWork(words())) ? moment().now + WEEK : null)
  const save = async () => {
    const chose = { pinned: pins() !== null, week: weeks() !== null }
    const how = { bank: bank(), pinned: pinned(), week: week(), chose }
    const [m, kept] = [same(), words()]
    const done = await (m ? sayAgain(m, how) : remember(kept, how, settings().main, instead()))
    if (!done) return
    // The sheet can be closed by now.
    if (begun?.text.trim() === kept) begun = null
    setSaved(done)
  }
  const again = () => {
    setSaved(null)
    setText('')
    setPins(null)
    setWeeks(null)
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
                  about={`choice ${undone().times}`}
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
                  <Busy testTag="another" kind="outline" offline large weight={1} act={again}>
                    Another one
                  </Busy>
                  <Busy testTag="done" kind="primary" offline large weight={1} act={() => page.pop()}>
                    Done
                  </Busy>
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
                    same={same() !== null}
                    replace={instead() !== null}
                    undone={undone().why}
                    onReplace={(on) => choose(on ? old() : null)}
                  />
                )}
              </Show>
              <Show when={full()}>
                <Column gap={10} padding={[22, 16, 0, 16]}>
                  <Heading text="How to tell it" />
                  <Telling
                    how={{ pinned: pinned(), bank: bank(), until: until(), names: namesWork(words()) }}
                    onWhen={setPins}
                    onWhere={setChosen}
                    onEnd={setWeeks}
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
function Knows(props: {
  memory: Memory
  same: boolean
  replace: boolean
  /** Why what was chosen is not any more. */
  undone: string
  onReplace: (on: boolean) => void
}) {
  const steady = useHand(() => mark(props.memory))
  /** A choice made as the card changed is not of what it says now: it is shown, and taken back. */
  const [missed, setMissed] = createSignal(false)
  const choose = (on: boolean) => {
    if (steady()) return props.onReplace(on)
    setMissed(on)
    setTimeout(() => setMissed(false), 0)
  }
  const meta = () => {
    const m = props.memory
    const told = m.pinned ? 'in every chat' : ends(m.until, moment())
    return [place(m.bank).name, heard(m, moment()), told].filter(Boolean).join(' · ')
  }
  return (
    <Column padding={[16, 16, 0, 16]}>
      <Card tone="warning" gap={10} testTag="knows">
        <Text role="micro" tone="warning">
          IT ALREADY KNOWS
        </Text>
        <Text role="large">{props.memory.text}</Text>
        <Text role="small" tone="muted">
          {meta()}
        </Text>
        <Show when={!props.same} fallback={<Text role="small">These very words: it counts as said once more.</Text>}>
          <Segmented
            testTag="keep"
            options={['Both are true', 'Replace that one']}
            selected={props.replace || missed() ? 1 : 0}
            onSelect={(i: number) => choose(i === 1)}
          />
          <Text role="small" tone="warning" testTag="undone" visible={props.undone !== ''} text={props.undone} />
        </Show>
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
                  about={mark(old())}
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
