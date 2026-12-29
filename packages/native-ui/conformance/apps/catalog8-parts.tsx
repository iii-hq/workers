/** Catalogue 8, the pieces that show the parts of a whole: Ring, Road, Blocks, Meter, HeatGrid and Pin; the same in a List and a widget. */
import {
  type Block,
  Blocks,
  Button,
  Column,
  createList,
  createSignal,
  defineApp,
  defineWidget,
  HeatGrid,
  List,
  ListRow,
  Meter,
  Page,
  type Part,
  Pin,
  Ring,
  type RingArc,
  Road,
  Text,
  Widget,
} from '@iii-dev/native-ui'

const day = (date: number, month = 12) => Date.UTC(month === 1 ? 2027 : 2026, month - 1, date, 12)
const parts = (done: number, review: number, doing: number, todo: number): Part[] => [
  { state: 'done', value: done },
  { state: 'review', value: review },
  { state: 'doing', value: doing },
  { state: 'todo', value: todo },
]
const MILESTONES: RingArc[] = [
  { id: 'retry', label: 'Retry policy, done', n: 1, parts: parts(14, 0, 0, 0) },
  { id: 'signed', label: 'Signed payloads, 2 days late', n: 2, parts: parts(7, 1, 3, 1) },
  { id: 'audit', label: 'Security audit, waits for you', n: 3, tone: 'attention', parts: parts(4, 1, 2, 3), value: 10 },
]
const TICKETS: Block[] = [
  { state: 'done', id: 'KAN-41', label: 'Sign with HMAC' },
  { state: 'review', id: 'KAN-52', label: 'Rotate the keys' },
  { state: 'todo', id: 'KAN-58', label: 'How long should both keys work?', ask: true },
  { state: 'doing', id: 'KAN-47', label: 'Verify in the SDK', live: true },
  { state: 'todo' },
]

function Root() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const [round, setRound] = createSignal(0)
  const projects = createList({
    key: 'id',
    items: [
      { id: 'web', name: 'Webhooks v2', n: 1, hue: 'teal' as const, parts: parts(24, 3, 4, 13), lands: day(9, 1) },
      { id: 'docs', name: 'Docs site', n: 2, hue: 'none' as const, parts: parts(9, 1, 1, 4), lands: null },
    ],
  })
  return (
    <Page title="Projects">
      <Column gap={12}>
        <Ring
          testTag="ring"
          label="Webhooks v2, 24 of 44 done, 4 days late"
          parts={parts(24 + round(), 3, 4, 13 - round())}
          arcs={round() === 2 ? [] : MILESTONES}
          hue="teal"
          text={picked() ? '7' : '55'}
          unit={picked() ? '/12' : '%'}
          detail={picked() ? undefined : '24 of 44 done'}
          size={184}
          selected={picked()}
          numbers
          onSelect={setPicked}
        />
        <Text testTag="said">{picked() ?? 'All of it'}</Text>
        <Road
          testTag="road"
          label="Due Dec 20, lands Dec 22, 2 days late"
          from={day(1)}
          due={day(20)}
          lands={round() ? day(19) : day(22)}
          hue="teal"
          words={{ now: 'Today', due: 'Dec 20', lands: 'Dec 22' }}
        />
        <Blocks
          testTag="tickets"
          label="Signed payloads, 1 of 5 done"
          size="square"
          side={22}
          hue="teal"
          items={TICKETS}
          selected={picked()}
          onSelect={setPicked}
        />
        <Meter
          a11yLabel="Webhooks v2"
          values={[24, 3, 4]}
          max={44}
          states={['done', 'review', 'doing']}
          hues={['teal']}
        />
        <Pin testTag="pin" n={2} hue="teal" size={round() ? 30 : undefined} />
        <HeatGrid
          a11yLabel="Tickets done, 3 weeks"
          rows={['Mon', 'Tue']}
          columns={['Nov 30', 'Dec 7', 'Dec 14']}
          cell={11}
          ink
          cells={[
            { r: 0, c: 0, level: 0.4 },
            { r: 1, c: 1, level: 1 },
            { r: 1, c: 2, ahead: true },
          ]}
        />
        <Button testTag="next" text="Next" onPress={() => setRound((n) => n + 1)} />
        <List
          testTag="projects"
          source={projects}
          templates={[
            (project) => (
              <Column gap={8}>
                <ListRow
                  title={project.name}
                  leading={<Ring size={44} label={project.name} parts={project.parts} hue={project.hue} />}
                  trailing={<Pin n={project.n} hue={project.hue} size={18} />}
                  onPress={(row) => projects.update(row.id, { parts: parts(30, 3, 4, 7), lands: day(2, 1) })}
                />
                <Road label={project.name} from={day(1)} due={day(5, 1)} lands={project.lands} hue={project.hue} />
              </Column>
            ),
          ]}
        />
      </Column>
    </Page>
  )
}

const pulse = defineWidget({
  title: 'A project',
  icon: 'layers',
  sizes: ['M'],
  view: () => (
    <Widget title="Webhooks v2">
      <Ring
        size={72}
        label="24 of 44 done"
        parts={parts(24, 3, 4, 13)}
        arcs={MILESTONES}
        hue="teal"
        text="55"
        unit="%"
      />
      <Road label="Lands Jan 9, 4 days late" from={day(9, 11)} due={day(5, 1)} lands={day(9, 1)} hue="teal" />
      <Blocks label="1 of 5 done" size="square" hue="teal" items={TICKETS} />
    </Widget>
  ),
})

defineApp({ catalog: 8, pages: { root: Root }, widgets: { pulse } })
