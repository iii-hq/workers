/**
 * Steps shows steps or milestones with a state each (pending, active, done,
 * blocked, failed, skipped), down a rail or across. `onSelect(index)` gets the step tapped.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  Page,
  Row,
  Scroll,
  type StepItem,
  Steps,
  Text,
} from '@iii-dev/native-ui'

const PLAN = ['Plan', 'Build', 'Test', 'Review', 'Release']

const ALL: StepItem[] = [
  { title: 'Done', detail: 'Finished at 10:42', state: 'done' },
  { title: 'Active', detail: 'With a progress bar', state: 'active', progress: 0.6 },
  { title: 'Blocked', detail: 'Waiting on a question', state: 'blocked' },
  { title: 'Failed', detail: 'The build broke', state: 'failed' },
  { title: 'Skipped', state: 'skipped' },
  { title: 'Pending', state: 'pending' },
]

function Root() {
  const [at, setAt] = createSignal(1)
  const [picked, setPicked] = createSignal('Tap a step')
  const items = (): StepItem[] =>
    PLAN.map((title, i) => ({
      title,
      detail: i < at() ? 'Done' : i === at() ? 'In progress' : undefined,
      state: i < at() ? 'done' : i === at() ? 'active' : 'pending',
      progress: i === at() ? 0.4 : undefined,
    }))
  return (
    <Page title="Steps">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Text role="micro" tone="muted">
            horizontal
          </Text>
          <Steps axis="horizontal" items={items()} onSelect={(i) => setPicked(`${PLAN[i]} (${i})`)} />
          <Row gap={8}>
            <Button small kind="outline" enabled={at() > 0} onPress={() => setAt(at() - 1)}>
              Back
            </Button>
            <Button small kind="primary" enabled={at() < PLAN.length} onPress={() => setAt(at() + 1)}>
              Advance
            </Button>
          </Row>
          <Text role="small" tone="muted">
            {picked()}
          </Text>
          <Text role="micro" tone="muted">
            vertical, every state
          </Text>
          <Steps items={ALL} onSelect={(i) => setPicked(`${ALL[i].title} (${i})`)} />
          <Text role="micro" tone="muted">
            horizontal, compact
          </Text>
          <Steps axis="horizontal" compact items={ALL} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
