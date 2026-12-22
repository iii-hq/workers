/** One message that gave up: why, what is inside, and the three ways on: back, fixed, or away. */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createSignal,
  EmptyState,
  IconButton,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Show,
  type StepItem,
  Steps,
  Text,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { lookedText, mayBeHeld, type Outcome, replace, throwAway, tryOne } from '../actions'
import { tookText } from '../few'
import { Apart, Changes, createDraft, type Draft, hasFields, Inside, letterLine, typedTooLong, Why } from '../letter'
import type { Letter, NotYet } from '../model/api'
import { missedText, unheardText, waitOf } from '../model/pace'
import { aboutText, clockTime, count, grouped, MINUTE, whenText } from '../model/time'
import {
  clock,
  clockNow,
  deadCount,
  deadOf,
  find,
  further,
  isActing,
  LOOK,
  lettersOf,
  now,
  overview,
  queueOf,
  type Trial,
  trialOf,
  useLetters,
  why,
} from '../store'
import { Headline, Inset, NoneRead, Stale, Waiting } from '../ui'

type End = 'back' | 'fixed' | 'thrown' | 'gone'

export function MessagePage(props: { params: JsonObject }) {
  const queue = String(props.params.queue ?? '')
  const id = String(props.params.id ?? '')
  const found = () => lettersOf(queue).find((l) => l.id === id)
  /** Kept once seen: the page goes on after the message left. */
  const [letter, setLetter] = createSignal<Letter | null>(untrack(found) ?? null)
  createEffect(() => {
    const l = found()
    if (l) setLetter(l)
  })
  useLetters(() => [queue])
  return (
    <Show when={letter()} fallback={<NotThere queue={queue} id={id} found={setLetter} />}>
      {(l: Accessor<Letter>) => <Message queue={queue} letter={l} fix={props.params.fix === true} />}
    </Show>
  )
}

function NotThere(props: { queue: string; id: string; found: (letter: Letter) => void }) {
  // It may be after the ones that are read here: the worker looks for it then.
  const [look, setLook] = createSignal<'on' | 'over' | NotYet | Error | null>(null)
  let ms = LOOK
  const lookOn = async () => {
    setLook('on')
    try {
      const { letters, notYet } = await find(props.queue, [props.id], { shorten: true }, ms)
      if (letters.length) return props.found(letters[0])
      ms = further(ms)
      setLook(notYet ?? 'over')
    } catch (e) {
      setLook(e instanceof Error ? e : new Error(String(e)))
    }
  }
  createEffect(() => {
    if (deadOf(props.queue)?.more && untrack(look) === null) void lookOn()
  })
  const short = () => {
    const l = look()
    return l && typeof l === 'object' ? l : null
  }
  const known = () => overview() && (deadOf(props.queue) || !queueOf(props.queue)?.dead) && look() !== 'on'
  return (
    <Page title="A message" subtitle={props.queue}>
      <Show when={known()} fallback={<Waiting />}>
        <NoneRead queue={props.queue} allBack>
          <Show
            when={short()}
            fallback={
              <EmptyState
                testTag="message-gone"
                icon="inbox"
                title={mayBeHeld() ? 'It isn’t in the line now' : 'It is not here any more'}
                description={
                  mayBeHeld()
                    ? 'It went back, someone threw it away, or another worker is holding it.'
                    : 'It went back in line, or someone threw it away.'
                }
              />
            }
          >
            {(how: Accessor<NotYet | Error>) => (
              <EmptyState
                testTag="message-not-yet"
                icon="search"
                title={how() instanceof Error ? 'Couldn’t look for it' : 'Not there yet'}
                description={
                  how() instanceof Error ? why(how()) : `${lookedText(how() as NotYet)}. It can take minutes.`
                }
                actions={
                  <Button testTag="look-further" small onPress={() => void lookOn()}>
                    {how() instanceof Error ? 'Retry' : 'Look further'}
                  </Button>
                }
              />
            )}
          </Show>
        </NoneRead>
      </Show>
    </Page>
  )
}

function Message(props: { queue: string; letter: Accessor<Letter>; fix: boolean }) {
  const draft = createDraft(props.queue, props.letter)
  // One of a named queue that is not set up now is refused by the worker: nothing says what its envelope means.
  const canFix = () =>
    overview()?.can.replace === true &&
    !(props.letter().calls && !queueOf(props.queue)?.rules) &&
    hasFields(props.letter())
  const [fixing, setFixing] = createSignal(props.fix && untrack(canFix))
  const [diff, setDiff] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  const [end, setEnd] = createSignal<End | null>(null)
  const free = () => iii.env.online && !busy() && !isActing(props.queue)
  const copy = async () => {
    await iii.clipboard.writeText(JSON.stringify(draft.data(), null, 2))
    iii.ui.toast(props.letter().cut.length ? 'Copied the part that shows here' : 'Copied what is inside')
  }
  const act = async (what: End, go: () => Promise<Outcome>) => {
    if (busy()) return
    setBusy(true)
    const outcome = await go()
    if (outcome) setEnd(outcome === 'gone' ? 'gone' : what)
    setBusy(false)
  }
  const putBack = () =>
    draft.changes().length
      ? act('fixed', () => replace(props.queue, props.letter(), draft.data(), draft.changes()))
      : act('back', () => tryOne(props.queue, props.letter()))
  const discard = () => {
    draft.reset()
    setFixing(false)
  }
  return (
    <Page
      title={draft.title()}
      subtitle={letterLine(props.queue, props.letter())}
      actions={<IconButton testTag="copy" icon="copy" label="Copy what is inside" onPress={() => void copy()} />}
      bottom={
        <Show when={!end()}>
          <Show
            when={fixing()}
            fallback={
              <Row gap={8} padding={[8, 16]}>
                <IconButton
                  testTag="throw"
                  icon="trash-2"
                  label="Throw away"
                  tone="danger"
                  enabled={free()}
                  onPress={() =>
                    void act('thrown', () => throwAway(props.queue, [props.letter()], { name: draft.title() }))
                  }
                />
                <Button
                  testTag="fix"
                  kind="outline"
                  icon="pencil"
                  weight={1}
                  visible={canFix()}
                  onPress={() => setFixing(true)}
                >
                  Fix it
                </Button>
                <Button
                  testTag="put-back"
                  kind="primary"
                  weight={1}
                  loading={busy()}
                  enabled={free()}
                  onPress={() => void putBack()}
                >
                  Put back
                </Button>
              </Row>
            }
          >
            <Row gap={8} padding={[8, 16]} align="center">
              <Column weight={1}>
                <Text role="strong" testTag="changes-count">
                  {draft.changes().length ? count(draft.changes().length, 'change') : 'No change yet'}
                </Text>
                <Text
                  role="small"
                  tone="muted"
                  testTag="diff-toggle"
                  onPress={draft.changes() ? () => setDiff(!diff()) : undefined}
                >
                  {!draft.changes() ? 'It goes back as it is' : diff() ? 'Hide the diff' : 'See the diff'}
                </Text>
              </Column>
              <Button testTag="discard" kind="ghost" enabled={!busy()} onPress={discard}>
                {draft.changes().length ? 'Discard' : 'Cancel'}
              </Button>
              <Button
                testTag="put-back"
                kind="primary"
                loading={busy()}
                enabled={free() && !typedTooLong(draft).length}
                onPress={() => void putBack()}
              >
                Put back
              </Button>
            </Row>
          </Show>
        </Show>
      }
    >
      <Show
        when={end()}
        fallback={
          <Scroll testTag="message" gap={20} padding={[16, 0, 32, 0]}>
            <Inset gap={20}>
              <Stale />
              <Show when={!fixing()}>
                <Why letter={props.letter()} />
              </Show>
              <Apart draft={draft} />
              <Inside draft={draft} editable={fixing()} title={fixing() ? 'CHANGE WHAT IS WRONG' : 'WHAT IS INSIDE'} />
            </Inset>
            <Show when={fixing() && diff() && draft.changes().length}>
              <Changes draft={draft} />
            </Show>
          </Scroll>
        }
      >
        {(how) => <Ended queue={props.queue} draft={draft} end={how()} />}
      </Show>
    </Page>
  )
}

/** Where a message that went back is now: the last step of the way it goes. */
export function whereabouts(queue: string, trial: Trial | undefined): StepItem {
  const again = 'If it gives up again, it comes back to the list.'
  const q = queueOf(queue)
  const ahead = q?.waiting ?? null
  switch (trial?.state) {
    case 'running':
      return { title: 'It is being handled', detail: again, state: 'active' }
    case 'again':
      return {
        title: 'It failed once more',
        detail: `The next try is at ${whenText(clock(), trial.nextAt ?? now(), now(), true)}.`,
        state: 'active',
      }
    case 'done':
      return {
        title: 'Handled',
        end: trial.took === null ? undefined : tookText(trial.took),
        state: 'done',
      }
    case 'failed':
      return { title: 'It gave up again', detail: trial.error ?? 'It is among the ones that gave up.', state: 'failed' }
    case 'gone': {
      if (q?.unheard) return { title: 'It waits', detail: unheardText(q), state: 'active' }
      const { notYet } = trial
      const known = notYet
        ? `${lookedText(notYet)} that gave up: it is not there yet.`
        : 'Nothing here says what became of it.'
      return { title: 'It left the list', detail: `${known} ${again}`, state: 'done' }
    }
    default: {
      const wait = q ? waitOf(q) : null
      const missed = q && missedText(q)
      return {
        title: ahead !== null && ahead > 1 ? `Waits with ${grouped(ahead - 1)} others` : 'In line',
        detail: missed
          ? `${missed[0].toUpperCase()}${missed.slice(1)}. ${again}`
          : wait !== null && wait > 0
            ? `Handled in ${aboutText(wait)}. ${again}`
            : again,
        end: wait !== null && wait > MINUTE ? whenText(clock(), now() + wait, now()) : undefined,
        state: 'active',
      }
    }
  }
}

function Ended(props: { queue: string; draft: Draft; end: End }) {
  const page = usePage()
  const left = () => {
    const q = queueOf(props.queue)
    return q ? deadCount(q) : 0
  }
  const trial = () => {
    const t = trialOf(props.queue)
    return t?.id === props.draft.letter().id ? t : undefined
  }
  // When it was done: the page is drawn with it.
  const at = clockTime(clock(), clockNow())
  const tries = () => queueOf(props.queue)?.rules?.tries ?? props.draft.letter().attempts
  const items = (): StepItem[] => {
    if (props.end === 'thrown') {
      return [
        { title: `Taken out of ${props.queue}`, detail: 'It is deleted, and nobody gets it.', state: 'done', end: at },
      ]
    }
    if (props.end === 'gone') {
      return [
        {
          title: mayBeHeld() ? 'It was not found' : 'It had left the list',
          detail: mayBeHeld()
            ? 'Another worker may be holding it. Or it went back before, or someone threw it away. Nothing was done to it now.'
            : 'It went back in line before, or someone threw it away. Nothing was done to it now.',
          state: 'pending',
          end: at,
        },
      ]
    }
    const own = `its ${count(tries(), 'try', 'tries')} again`
    return [
      props.end === 'fixed'
        ? {
            title: 'Changed, and put back in one step',
            detail: `The same message with ${own}: there is no old one left.`,
            state: 'done',
            end: at,
          }
        : { title: 'Taken from the ones that gave up', detail: `As it was, with ${own}.`, state: 'done', end: at },
      whereabouts(props.queue, trial()),
    ]
  }
  const title = {
    back: 'Back in line',
    fixed: 'Fixed, and back in line',
    thrown: 'Thrown away',
    gone: mayBeHeld() ? 'It isn’t in the line now' : 'It was not there any more',
  }
  return (
    <Scroll testTag="ended" gap={20} padding={[16, 0, 32, 0]}>
      <Inset gap={20}>
        <Headline testTag="ended-title" text={`*${title[props.end]}*`} />
        <Steps testTag="ended-steps" items={items()} />
      </Inset>
      <Show when={props.end === 'fixed'}>
        <Changes draft={props.draft} done />
      </Show>
      <Inset>
        <Button testTag="ended-back" kind="outline" onPress={() => iii.nav.pop(page)}>
          {left() ? `Back to the other ${left() === 1 ? 'one' : grouped(left())}` : 'Back'}
        </Button>
      </Inset>
    </Scroll>
  )
}
