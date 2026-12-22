/** A task in one sentence: "in this app, until this is true". It stops to ask, and goes on. */

import {
  Button,
  Card,
  Column,
  createSignal,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  type StepItem,
  Steps,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { endTask, nameFor, runTask, taskOf } from '../state'

export function TaskPage(props: { params: JsonObject }) {
  const page = usePage()
  const id = String(props.params.session ?? '')
  const task = () => taskOf(id)
  const [app, setApp] = createSignal(task()?.app ?? '')
  const [goal, setGoal] = createSignal(task()?.goal ?? '')
  const [answer, setAnswer] = createSignal('')
  const ready = () => iii.env.online && app().trim() !== '' && goal().trim() !== ''

  const start = () => {
    if (ready()) void runTask(id, app().trim(), goal().trim(), {})
  }
  const goOn = () => {
    const t = task()
    if (!t?.asks || !iii.env.online) return
    const inputs = { ...t.inputs, [t.asks]: answer() }
    setAnswer('')
    void runTask(id, t.app, t.goal, inputs)
  }
  const steps = (): StepItem[] => {
    const t = task()
    if (!t) return []
    return [
      ...t.steps.map((s): StepItem => ({ title: s.title, state: s.ok ? 'done' : 'failed' })),
      ...(t.running ? [{ title: 'Choosing the next step', state: 'active' as const }] : []),
      ...(t.asks ? [{ title: `Type into “${t.asks}”`, detail: 'Waits for you', state: 'blocked' as const }] : []),
    ]
  }

  return (
    <Page
      testTag="task-page"
      title="A task"
      subtitle={nameFor(id)}
      bottom={
        <Show when={!task()}>
          <Column padding={[10, 16]}>
            <Button testTag="task-start" kind="primary" enabled={ready()} onPress={start}>
              Start
            </Button>
          </Column>
        </Show>
      }
    >
      <Show
        when={task()}
        fallback={
          <Column padding={16} gap={16}>
            <TextField
              testTag="task-app"
              label="In this app"
              placeholder="Its name, as it shows"
              autocorrect={false}
              value={app()}
              onChange={setApp}
            />
            <TextField
              testTag="task-goal"
              label="Until"
              placeholder="the contact Ana is saved and listed"
              hint="Say how it should look in the end, not the clicks to make."
              lines={3}
              value={goal()}
              onChange={setGoal}
            />
            <Text role="small" tone="muted">
              It presses and fills in what it needs to get there, without asking about each step. Don't use it for
              something you can't undo.
            </Text>
          </Column>
        }
      >
        <Scroll weight={1} gap={16} padding={16}>
          <Column gap={2}>
            <Text role="large" tone="muted">{`In ${task()?.app}, until`}</Text>
            <Text role="heading">{task()?.goal}</Text>
          </Column>
          <Show when={task()?.asks} keyed>
            {(field: string) => (
              <Card testTag="task-asks" tone="attention" gap={10}>
                <Text role="strong">{`What goes in “${field}”?`}</Text>
                <TextField
                  testTag="task-answer"
                  value={answer()}
                  imeAction="done"
                  onChange={setAnswer}
                  onSubmit={goOn}
                />
                <Row gap={8}>
                  <Button
                    testTag="task-end"
                    kind="outline"
                    onPress={() => {
                      endTask(id)
                      page.pop()
                    }}
                  >
                    End it here
                  </Button>
                  <Button testTag="task-go-on" kind="primary" weight={1} enabled={answer() !== ''} onPress={goOn}>
                    Answer and go on
                  </Button>
                </Row>
              </Card>
            )}
          </Show>
          <Show when={task()?.end}>
            {(end) => (
              <StatusPanel
                testTag="task-end-panel"
                variant={end().ok ? 'success' : 'warn'}
                headline={end().ok ? 'Finished' : 'It stopped'}
                detail={end().text}
                action={
                  <Button testTag="task-again" small onPress={() => endTask(id)}>
                    {end().ok ? 'New task' : 'Change it'}
                  </Button>
                }
              />
            )}
          </Show>
          <Show when={steps().length > 0} fallback={<Spinner />}>
            <Steps testTag="task-steps" items={steps()} />
          </Show>
        </Scroll>
      </Show>
    </Page>
  )
}
