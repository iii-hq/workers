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

// The sheet as it was left, while the app runs: closed and opened again, whoever opens it, it goes on from there.
const [text, setText] = createSignal('')
/** Where it is told: where the sheet was opened from, or the place chosen since. */
const [at, setPlace] = createSignal<string | null>(null)
/** What the person chose; null: nothing, and it is told as what it knows is, or as any new one. */
const [pins, setPins] = createSignal<boolean | null>(null)
const [weeks, setWeeks] = createSignal<boolean | null>(null)
/** The one the new words take the place of, as it was when that was chosen. */
const [instead, setInstead] = createSignal<Memory | null>(null)
/** Why that is asked again ('': it is not), and how many times it was. */
const [undone, setUndone] = createSignal({ why: '', times: 0 })
/** Whether it is being remembered, and what came of it. */
const [busy, setBusy] = createSignal(false)
const [saved, setSaved] = createSignal<Saved | null>(null)
/**
 * Which draft this is, the one that was sent, and the one that what it takes the place of was chosen for. What the
 * person types or chooses makes it another one, whatever it says: the very same words can be for another place.
 */
let [draft, sent, chosen] = [0, 0, 0]
const words = () => text().trim()
/** What came of asking for more of `was`; closed meanwhile, the sheet is another one's, which keeps its own. */
const after = (was: Saved, now: Saved | null): void => void setSaved((saved) => (saved === was ? now : saved))

const choose = (m: Memory | null): void => {
  setUndone(({ times }) => ({ why: '', times }))
  setInstead(m)
}
/** Another one: it begins with what was typed on while the last one was being remembered, if anything was. */
const again = (): void => {
  setSaved(null)
  // What the last one took the place of was chosen for that.
  if (chosen <= sent) choose(null)
  if (draft > sent) return
  setText('')
  setPins(null)
  setWeeks(null)
}

/** Each thing the person does to it. */
const type = (text: string): void => {
  if (text.trim() !== words()) draft++
  setText(text)
}
const bySelf =
  <T,>(set: (value: T) => unknown) =>
  (value: T): void => {
    draft++
    set(value)
  }

export function NewPage(props: { params: JsonObject }) {
  const page = usePage()
  untrack(() => {
    // Remembered since: this is another one.
    if (saved()) again()
    if (words()) return
    setText(typeof props.params.text === 'string' ? props.params.text : '')
    setPlace(typeof props.params.bank === 'string' ? props.params.bank : null)
    setPins(null)
    setWeeks(null)
  })
  const full = () => !tooShort(words())
  // When it is there; else about the person.
  const bank = () => places().find((p) => p.bank === at())?.bank ?? settings().main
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
  const until = () => (!pinned() && (week() || namesWork(words())) ? moment().now + WEEK : null)
  const save = async () => {
    const chose = { pinned: pins() !== null, week: weeks() !== null }
    const how = { bank: bank(), pinned: pinned(), week: week(), chose }
    const m = same()
    sent = draft
    setBusy(true)
    const done = await (m ? sayAgain(m, how) : remember(words(), how, settings().main, instead())).finally(() =>
      setBusy(false),
    )
    if (done) setSaved(done)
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
                  enabled={full() && !tooLong(words()) && !busy()}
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
                      const was = done()
                      if (await undo(was.changes)) after(was, null)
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
                  onChange={type}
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
                    onReplace={(on) => {
                      chosen = ++draft
                      choose(on ? old() : null)
                    }}
                  />
                )}
              </Show>
              <Show when={full()}>
                <Column gap={10} padding={[22, 16, 0, 16]}>
                  <Heading text="How to tell it" />
                  <Telling
                    how={{ pinned: pinned(), bank: bank(), until: until(), names: namesWork(words()) }}
                    onWhen={bySelf(setPins)}
                    onWhere={bySelf(setPlace)}
                    onEnd={bySelf(setWeeks)}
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

function Done(props: { saved: Saved }) {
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
                  act={async () => {
                    const was = props.saved
                    after(was, await replaced(was, old()))
                  }}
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
