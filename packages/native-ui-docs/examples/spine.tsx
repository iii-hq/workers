/**
 * Spine is a line of time down the page: a date and a mark at the start, and
 * beside them whatever the child is, with buttons in it too. It is what a
 * phone has room for in place of a Timeline. `items` are one per child, in
 * the order they are to be read.
 */
import {
  Blocks,
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  type Hue,
  Page,
  Row,
  Scroll,
  Spine,
  Text,
} from '@iii-dev/native-ui'

function Milestone(props: { name: string; hue: Hue; done: number; all: number; says: string; late?: boolean }) {
  return (
    <Card gap={10}>
      <Row justify="spaceBetween">
        <Text role="strong">{props.name}</Text>
        <Text role="small" tone={props.late ? 'attention' : 'success'}>
          {props.says}
        </Text>
      </Row>
      <Blocks
        label={`${props.done} of ${props.all} done`}
        hue={props.hue}
        items={Array.from({ length: props.all }, (_, i) => ({
          state: i < props.done ? 'done' : i === props.done ? 'doing' : 'todo',
        }))}
      />
    </Card>
  )
}

function Root() {
  const [answer, setAnswer] = createSignal('')
  return (
    <Page title="What lands next">
      <Scroll weight={1}>
        <Column padding={16}>
          <Spine
            items={[
              { mark: 'done', label: 'Dec 1', detail: 'done', tone: 'muted' },
              { mark: 'now', label: 'Today', detail: 'Tuesday' },
              answer()
                ? { mark: 'dot', label: 'Answered' }
                : { mark: 'ask', label: 'For you', detail: '1 of 4', tone: 'attention' },
              { mark: 'due', label: 'Dec 20', detail: '5 days' },
              { mark: 'due', label: 'Dec 23', detail: '8 days' },
            ]}
          >
            <Text tone="muted">Retry policy</Text>
            <Text role="small">7 agents are working</Text>
            <Card tone={answer() ? 'default' : 'attention'} gap={10}>
              <Text role="strong">How long should both keys work?</Text>
              <Row gap={8} visible={!answer()}>
                <Button small weight={1} kind="soft" onPress={() => setAnswer('7 days')}>
                  7 days
                </Button>
                <Button small weight={1} kind="primary" onPress={() => setAnswer('30 days')}>
                  30 days
                </Button>
              </Row>
              <Text role="small" tone="muted" visible={!!answer()}>
                {`You said ${answer()}`}
              </Text>
            </Card>
            <Milestone name="Signed payloads" hue="blue" done={7} all={12} says="2 days late" late />
            <Milestone name="Last details" hue="teal" done={3} all={11} says="1 day early" />
          </Spine>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
