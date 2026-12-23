/**
 * A task on the computer the worker runs on (D16): a sentence says it, the
 * steps show it, and when it needs a text nobody gave it, it asks here.
 */
import {
  type Accessor,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  on,
  Page,
  Row,
  Scroll,
  Sentence,
  Show,
  Spinner,
  type StepItem,
  Steps,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { FN, type Session, type Task, why } from '../model/api'
import { actTitle, SECOND, span } from '../model/words'
import { acts, change, loadSessions, nameOf, session, sessions, usePicture, useTask } from '../store'
import { Middle, More, Section, Thumb, tall, useBusy, useMeant, Waiting } from '../ui'
import { Gone } from './gone'
import { go } from './wall'

export function TaskPage(props: { params: JsonObject }) {
  const of = () => session(String(props.params.session ?? ''))
  return (
    <Show
      when={sessions()}
      fallback={
        <Page title="Computer">
          <Waiting />
        </Page>
      }
    >
      <Show when={of()} fallback={<Gone />}>
        {(s: Accessor<Session>) => <TaskOn of={s()} />}
      </Show>
    </Show>
  )
}

/**
 * Words the name of a field that hides what is typed has in it. Only where no
 * app says what the field is: one the person names before the task begins.
 */
const SECRET =
  /\b(pin|otp|pwd|cv[vc])\b|pass|secret|token|code|clave|senha|contrase|kennwort|parol|wachtwoord|l[öo]senord|adgangskode|salasana|has[łl]o|heslo|[şs]ifre|парол|סיסמ|كلمة|密码|密碼|パスワード|暗証|비밀번호/i
export const isSecret = (field: string): boolean => SECRET.test(field)

/** `Delivery, Count and Shelf` */
export const listed = (names: readonly string[]): string =>
  names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`

function TaskOn(props: { of: Session }) {
  const task = useTask(() => props.of)
  const [another, setAnother] = createSignal(false)
  const run = () => props.of.run
  // A run that began, here or elsewhere, is what there is to see.
  createEffect(
    on(
      createMemo(() => run()?.run),
      () => setAnother(false),
      { defer: true },
    ),
  )
  const form = () => another() || !run()
  const subtitle = () => {
    if (form()) return 'It uses the screen like a person would'
    const stage = run()?.stage
    const whose = run()?.conversation ? 'An agent’s task' : 'A task'
    return `${whose} ${stage === 'asking' ? 'waits for you' : stage === 'running' ? 'is on' : 'ended'}`
  }
  return (
    <Page
      title={form() ? `A task for ${nameOf(props.of)}` : nameOf(props.of)}
      subtitle={subtitle()}
      actions={<More of={props.of} />}
    >
      <Show
        when={props.of.reads || run()}
        fallback={
          <EmptyState
            testTag="cannot"
            icon="list-checks"
            title="No tasks on this computer"
            description="A task finds the buttons and fields of an app by name, and only the computer the engine runs on tells them. Here, take the wheel, or ask an agent in a chat."
          />
        }
      >
        <Show when={!form()} fallback={<Form of={props.of} from={task()} />}>
          <Show when={task()} fallback={<Spinner testTag="loading" padding={32} />}>
            {(t: Accessor<Task>) => <Told of={props.of} task={t()} onAnother={() => setAnother(true)} />}
          </Show>
        </Show>
      </Show>
    </Page>
  )
}

/** How it ended, and what that is worth. */
function ending(t: Task): { title: string; detail?: string; state: StepItem['state'] } {
  switch (t.status) {
    case 'done':
      return {
        title: 'It says the task is done',
        detail: 'That is its own reading of the screen: look at it yourself.',
        state: 'done',
      }
    case 'needs_text':
      return { title: 'Ended before you answered', state: 'pending' }
    case 'max_steps':
      return { title: 'It used all its steps', detail: 'It may be half done.', state: 'failed' }
    case 'deadline':
      return { title: 'It ran out of time', detail: 'It may be half done.', state: 'failed' }
    case 'stalled':
      return { title: 'What it did stopped changing anything', detail: t.reason ?? undefined, state: 'failed' }
    case 'blocked':
      return { title: 'It found no way on', detail: t.reason ?? undefined, state: 'failed' }
    case 'judge_unavailable':
      return { title: 'There is no model to choose its steps', detail: t.reason ?? undefined, state: 'failed' }
    case 'interrupted':
      return { title: 'Interrupted', detail: t.reason ?? undefined, state: 'failed' }
    default:
      return { title: 'It ended', detail: 'It didn’t say how.', state: 'pending' }
  }
}

function Told(props: { of: Session; task: Task; onAnother: () => void }) {
  const picture = usePicture(() => props.of, 5 * SECOND)
  const [busy, once] = useRunOnce(() => props.task)
  // "Start", "End it here" and "Another task" are at one place.
  const meant = useMeant(() => props.task.stage)
  const steps = createMemo((): StepItem[] => {
    const t = props.task
    const mine = acts()
      .filter((a) => a.run === t.run)
      .reverse()
    let from = t.startedAt
    const all: StepItem[] = mine.map((a) => {
      const took = a.at - from
      from = a.at
      return {
        title: actTitle(a),
        state: a.ok ? 'done' : 'failed',
        end: took >= 0 ? span(took) : undefined,
        ...(a.ok ? {} : { detail: 'The app refused it' }),
      }
    })
    if (t.stage === 'asking')
      return [...all, { title: `Type into “${t.asks ?? 'a field'}”`, state: 'pending', end: 'waits' }]
    if (t.stage === 'running') return [...all, { title: 'Choosing the next step', state: 'active' }]
    return [...all, ending(t)]
  })
  const end = () => once(() => endRun(props.of, props.task))
  const width = () => Math.min(568, iii.env.width - 32)
  return (
    <Middle>
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Sentence
            testTag="sentence"
            role="title"
            parts={[
              'In',
              { id: 'app', text: props.task.appName ?? props.task.app, label: 'the app' },
              ', until',
              { id: 'goal', text: props.task.goal, label: 'the goal' },
            ]}
          />
          <Card padding={1} testTag="screen" onPress={() => go.live(props.of)}>
            <Thumb
              of={props.of}
              picture={picture()}
              width={width() - 2}
              height={Math.min(260, tall(props.of, width()))}
            />
          </Card>
          <Show when={props.task.stage === 'asking'}>
            <Question of={props.of} task={props.task} />
          </Show>
          <Steps testTag="steps" items={steps()} />
        </Column>
      </Scroll>
      <Show when={props.task.stage !== 'asking'}>
        <Row gap={12} padding={16}>
          <Show
            when={props.task.stage === 'running'}
            fallback={
              <Button
                testTag="another"
                kind="primary"
                weight={1}
                visible={props.of.reads}
                onPress={() => meant() && props.onAnother()}
              >
                Another task
              </Button>
            }
          >
            <Button testTag="end" weight={1} loading={busy()} onPress={() => meant() && void end()}>
              End it here
            </Button>
          </Show>
        </Row>
      </Show>
    </Middle>
  )
}

/**
 * Something done to a run, once: it is on its way until the run that is
 * shown went on, or is another one. `work` says whether it was done.
 */
function useRunOnce(task: () => Task): [Accessor<boolean>, (work: () => Promise<boolean>) => Promise<void>] {
  const [busy, once] = useBusy()
  const at = () => `${task().run} ${task().stage}`
  const [done, setDone] = createSignal('')
  const on = () => busy() || done() === at()
  return [
    on,
    async (work) => {
      if (on()) return
      const was = at()
      await once(async () => {
        if (await work()) setDone(was)
      })
    },
  ]
}

/** Answering a run that stopped at a field, or ending it. */
export function useAnswer(of: () => Session, task: () => Task) {
  const [text, setText] = createSignal('')
  const [answering, answer] = useRunOnce(task)
  const [ending, endIt] = useRunOnce(task)
  const field = () => task().asks ?? 'the field'
  // Its app says it hides what is typed; its name is the second to say so.
  const secret = () => task().secret || isSecret(field())
  // Written for one question: never the answer to the next one.
  createEffect(
    on(
      () => `${task().run} ${task().asks}`,
      () => setText(''),
      { defer: true },
    ),
  )
  return {
    field,
    secret,
    text,
    setText,
    answering,
    ending,
    ready: () => task().answerable && text() !== '',
    send: () =>
      answer(async () => {
        const said = text()
        if (!said || ending()) return false
        try {
          // The worker has its goal and its app. What it stops at again, or
          // whatever comes of it, the next reading says.
          await change(FN.run, {
            session_id: of().session,
            goal: '',
            inputs: { [field()]: said },
            answers: task().run,
            background: true,
          })
          setText('')
          await loadSessions()
          return true
        } catch (e) {
          iii.ui.toast(why(e), 'error')
          return false
        }
      }),
    end: () => endIt(() => endRun(of(), task())),
  }
}

/** Ends the run the person saw, never one that began since. */
async function endRun(s: Session, task: Task): Promise<boolean> {
  try {
    const { was_running } = (await change(FN.runStop, { session_id: s.session, run: task.run })) as {
      was_running?: unknown
    }
    if (was_running === false) iii.ui.toast('It had ended already')
    await loadSessions()
    return true
  } catch (e) {
    iii.ui.toast(why(e), 'error')
    return false
  }
}

const TooLate = () => (
  <Text role="small" tone="attention" testTag="too-late">
    It waited too long and let go of what you gave it. End it, and start it again.
  </Text>
)

const AnswerField = (props: { answer: ReturnType<typeof useAnswer>; weight?: number }) => (
  <TextField
    testTag="answer-text"
    a11yLabel={props.answer.field()}
    weight={props.weight}
    value={props.answer.text()}
    placeholder={props.answer.secret() ? undefined : 'Its text'}
    keyboard={props.answer.secret() ? 'password' : 'text'}
    imeAction="send"
    autocorrect={false}
    onChange={props.answer.setText}
    onSubmit={() => void props.answer.send()}
  />
)

/** The question on the task's own page, with what comes after the answer. */
function Question(props: { of: Session; task: Task }) {
  const answer = useAnswer(
    () => props.of,
    () => props.task,
  )
  const gave = () => props.task.inputKeys
  return (
    <Card tone="attention" testTag="question" gap={12}>
      <Column gap={4}>
        <Text role="heading" testTag="asks">{`What goes in “${answer.field()}”?`}</Text>
        <Text role="small" tone="secondary">
          {gave().length ? `You gave it ${listed(gave())}, not this one.` : 'You gave it nothing to type.'}
        </Text>
      </Column>
      <Show when={props.task.answerable} fallback={<TooLate />}>
        <AnswerField answer={answer} />
      </Show>
      <Row gap={12}>
        <Button testTag="end" loading={answer.ending()} onPress={() => void answer.end()}>
          End it here
        </Button>
        <Button
          testTag="go-on"
          kind="primary"
          weight={1}
          loading={answer.answering()}
          enabled={answer.ready()}
          onPress={() => void answer.send()}
        >
          Answer and go on
        </Button>
      </Row>
      <Text role="small" tone="muted" visible={props.task.answerable}>
        It starts again from what the screen shows now.
      </Text>
    </Card>
  )
}

/** The same question among other things: what it is, on which computer, and the answer. */
export function Ask(props: { of: Session; task: Task; wide?: boolean }) {
  const answer = useAnswer(
    () => props.of,
    () => props.task,
  )
  const picture = usePicture(() => props.of, 5 * SECOND)
  const words = () => (
    <Column weight={props.wide ? undefined : 1} gap={2}>
      <Text role={props.wide ? 'heading' : 'strong'} testTag="asks">{`What goes in “${answer.field()}”?`}</Text>
      <Text role="small" tone="secondary" maxLines={3}>
        {props.wide
          ? `${nameOf(props.of)} stopped here. The task: ${props.task.goal}.`
          : `A task on ${nameOf(props.of)} waits: ${props.task.goal}.`}
      </Text>
    </Column>
  )
  return (
    <Card tone="attention" testTag={`ask-${props.of.session}`} gap={12}>
      <Show
        when={props.wide}
        fallback={
          <Row gap={12} align="center">
            <Thumb of={props.of} picture={picture()} width={104} />
            {words()}
          </Row>
        }
      >
        <Thumb of={props.of} picture={picture()} width={iii.env.width - 2 * 16 - 2 * 14} height={150} />
        {words()}
      </Show>
      <Show when={props.task.answerable} fallback={<TooLate />}>
        <Row gap={8} align="center">
          <AnswerField answer={answer} weight={1} />
          <Button
            testTag="go-on"
            kind="primary"
            loading={answer.answering()}
            enabled={answer.ready()}
            onPress={() => void answer.send()}
          >
            Answer
          </Button>
        </Row>
      </Show>
      <Button testTag="see-task" kind="ghost" small onPress={() => go.task(props.of)}>
        See what it did
      </Button>
    </Card>
  )
}

type Pair = { field: string; text: string }

function Form(props: { of: Session; from: Task | null }) {
  const [app, setApp] = createSignal(props.from?.appName ?? '')
  const [goal, setGoal] = createSignal('')
  const [slot, setSlot] = createSignal<'app' | 'goal'>('app')
  const [pairs, setPairs] = createSignal<readonly Pair[]>([])
  const [field, setField] = createSignal('')
  const [text, setText] = createSignal('')
  const [error, setError] = createSignal('')
  const [busy, once] = useBusy()
  const add = (): boolean => {
    const name = field().trim()
    if (!name || !text()) return false
    setPairs([...pairs().filter((p) => p.field.toLowerCase() !== name.toLowerCase()), { field: name, text: text() }])
    setField('')
    setText('')
    return true
  }
  const ready = () => app().trim() !== '' && goal().trim() !== ''
  const start = () =>
    once(async () => {
      // A pair that was written and not added is meant.
      add()
      setError('')
      try {
        await change(
          FN.run,
          {
            session_id: props.of.session,
            app_name: app().trim(),
            goal: goal().trim(),
            inputs: Object.fromEntries(pairs().map((p) => [p.field, p.text])),
            background: true,
            timeout_ms: 240_000,
            max_steps: 40,
          },
          30_000,
        )
        setPairs([])
        await loadSessions()
      } catch (e) {
        setError(why(e))
      }
    })
  return (
    <Middle>
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Sentence
            testTag="sentence"
            role="title"
            active={slot()}
            onSelect={(id) => setSlot(id === 'goal' ? 'goal' : 'app')}
            parts={[
              'In',
              { id: 'app', text: app(), label: 'the app' },
              ', until',
              { id: 'goal', text: goal(), label: 'the goal' },
            ]}
          />
          <Show
            when={slot() === 'app'}
            fallback={
              <TextField
                testTag="goal"
                label="What is true when it is done"
                value={goal()}
                lines={2}
                placeholder="For instance: delivery 4418 is on the stock sheet"
                onChange={setGoal}
              />
            }
          >
            <TextField
              testTag="app"
              label="The app’s name, as this computer writes it"
              value={app()}
              placeholder="Tally"
              imeAction="next"
              autocorrect={false}
              onChange={setApp}
              onSubmit={() => setSlot('goal')}
            />
          </Show>
          <Section title="WHAT IT MAY TYPE" testTag="inputs" side={0}>
            <Column>
              <For each={pairs()}>
                {(p) => (
                  <>
                    <ListRow
                      title={p.field}
                      subtitle={isSecret(p.field) ? 'Hidden' : p.text}
                      trailing={
                        <IconButton
                          testTag={`drop-${p.field}`}
                          icon="x"
                          label={`Remove ${p.field}`}
                          onPress={() => setPairs(pairs().filter((one) => one !== p))}
                        />
                      }
                    />
                    <Divider />
                  </>
                )}
              </For>
            </Column>
            <Row gap={8} align="center">
              <TextField
                testTag="field"
                a11yLabel="Field"
                weight={1}
                value={field()}
                placeholder="Field"
                imeAction="next"
                autocorrect={false}
                onChange={setField}
              />
              <TextField
                testTag="text"
                a11yLabel="Its text"
                weight={1}
                value={text()}
                placeholder="Text"
                keyboard={isSecret(field()) ? 'password' : 'text'}
                imeAction="done"
                autocorrect={false}
                onChange={setText}
                onSubmit={() => void add()}
              />
              <Button
                testTag="add-pair"
                kind="outline"
                enabled={!!field().trim() && !!text()}
                onPress={() => void add()}
              >
                Add
              </Button>
            </Row>
          </Section>
          <Text role="small" tone="muted">
            {`It presses buttons and types these in ${app().trim() || 'that app'}, nothing else. If a field needs other text, it stops and asks you.`}
          </Text>
          <Show when={error()}>
            <Text tone="danger" selectable testTag="failure">
              {error()}
            </Text>
          </Show>
        </Column>
      </Scroll>
      <Column padding={16}>
        <Button
          testTag="start"
          kind="primary"
          width={-1}
          loading={busy()}
          enabled={ready()}
          onPress={() => void start()}
        >
          {`Start on ${nameOf(props.of)}`}
        </Button>
      </Column>
    </Middle>
  )
}
