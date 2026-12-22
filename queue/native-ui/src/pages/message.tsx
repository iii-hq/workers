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
import { replace, throwAway, tryOne } from '../actions'
import { tookText } from '../few'
import { Apart, Changes, createDraft, type Draft, Inside, letterLine, Why } from '../letter'
import type { Letter } from '../model/api'
import { waitOf } from '../model/pace'
import { aboutText, clockTime, count, grouped, MINUTE, whenText } from '../model/time'
import { clock, deadCount, deadOf, lettersOf, loadDead, now, overview, queueOf, type Trial, trialOf } from '../store'
import { Headline, Inset, Stale, Waiting } from '../ui'

type End = 'back' | 'fixed' | 'thrown'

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
  createEffect(() => {
    if (overview() && !untrack(() => deadOf(queue))) void loadDead(queue)
  })
  return (
    <Show when={letter()} fallback={<NotThere queue={queue} />}>
      {(l: Accessor<Letter>) => <Message queue={queue} letter={l} fix={props.params.fix === true} />}
    </Show>
  )
}

function NotThere(props: { queue: string }) {
  return (
    <Page title="A message" subtitle={props.queue}>
      <Show when={overview() && deadOf(props.queue)} fallback={<Waiting />}>
        <EmptyState
          testTag="message-gone"
          icon="inbox"
          title="It is not here any more"
          description="It went back in line, or someone threw it away."
        />
      </Show>
    </Page>
  )
}

function Message(props: { queue: string; letter: Accessor<Letter>; fix: boolean }) {
  const draft = createDraft(props.queue, props.letter)
  const canFix = () => overview()?.can.replace === true
  const [fixing, setFixing] = createSignal(props.fix && untrack(canFix))
  const [diff, setDiff] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  const [end, setEnd] = createSignal<End | null>(null)
  const copy = async () => {
    await iii.clipboard.writeText(JSON.stringify(draft.data(), null, 2))
    iii.ui.toast('Copied what is inside')
  }
  const act = async (what: End, go: () => Promise<boolean>) => {
    if (busy()) return
    setBusy(true)
    if (await go()) setEnd(what)
    setBusy(false)
  }
  const putBack = () =>
    draft.changes()
      ? act('fixed', () => replace(props.queue, props.letter(), draft.data()))
      : act('back', () => tryOne(props.queue, props.letter()))
  const discard = () => {
    draft.set(draft.was())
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
                  enabled={iii.env.online && !busy()}
                  onPress={() => void act('thrown', () => throwAway(props.queue, [props.letter()], draft.title()))}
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
                  enabled={iii.env.online}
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
                  {draft.changes() ? count(draft.changes(), 'change') : 'No change yet'}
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
                {draft.changes() ? 'Discard' : 'Cancel'}
              </Button>
              <Button
                testTag="put-back"
                kind="primary"
                loading={busy()}
                enabled={iii.env.online}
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
            <Show when={fixing() && diff() && draft.changes()}>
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
    case 'failed': {
      const said = lettersOf(queue).find((l) => l.id === trial.id)?.error
      return { title: 'It gave up again', detail: said ?? 'It is back on the list.', state: 'failed' }
    }
    case 'gone':
      return { title: 'It is not on the list any more', detail: again, state: 'done' }
    default: {
      const wait = q ? waitOf(q) : null
      return {
        title: ahead !== null && ahead > 1 ? `Waits with ${grouped(ahead - 1)} others` : 'In line',
        detail: wait !== null && wait > 0 ? `Handled in ${aboutText(wait)}. ${again}` : again,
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
  const at = clockTime(clock(), Date.now())
  const tries = () => queueOf(props.queue)?.rules?.tries ?? props.draft.letter().attempts
  const items = (): StepItem[] => {
    if (props.end === 'thrown') {
      return [
        { title: `Taken out of ${props.queue}`, detail: 'It is deleted, and nobody gets it.', state: 'done', end: at },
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
  const title = { back: 'Back in line', fixed: 'Fixed, and back in line', thrown: 'Thrown away' }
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
