/**
 * Ring is how far something made of parts is. Inside, the whole: done, in
 * review, in progress, to do. Outside, an arc for each of its pieces, as long
 * as its share. A tap on an arc is `onSelect(id)`, one in the middle
 * `onSelect(null)`; what the middle says of the arc picked is the script's.
 */
import {
  Column,
  createMemo,
  createSignal,
  defineApp,
  Page,
  type Part,
  Ring,
  Row,
  Scroll,
  Text,
} from '@iii-dev/native-ui'

const parts = (done: number, review: number, doing: number, todo: number): Part[] => [
  { state: 'done', value: done },
  { state: 'review', value: review },
  { state: 'doing', value: doing },
  { state: 'todo', value: todo },
]
const MILESTONES = [
  { id: 'retry', n: 1, name: 'Retry policy', done: 14, all: 14, says: 'done Dec 1', parts: parts(14, 0, 0, 0) },
  { id: 'signed', n: 2, name: 'Signed payloads', done: 7, all: 12, says: '2 days late', parts: parts(7, 1, 3, 1) },
  { id: 'audit', n: 3, name: 'Security audit', done: 3, all: 9, says: '2 days early', parts: parts(3, 1, 1, 4) },
  { id: 'ga', n: 4, name: 'Dashboard GA', done: 0, all: 9, says: '4 days late', parts: parts(0, 1, 0, 8) },
]

function Root() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const m = createMemo(() => MILESTONES.find((x) => x.id === picked()))
  return (
    <Page title="Webhooks v2">
      <Scroll weight={1}>
        <Column gap={20} padding={16} align="center">
          <Ring
            label="Webhooks v2, 24 of 44 done, 4 days late"
            size={240}
            hue="blue"
            parts={m()?.parts ?? parts(24, 3, 4, 13)}
            arcs={MILESTONES.map((x) => ({ id: x.id, n: x.n, label: `${x.name}, ${x.says}`, parts: x.parts }))}
            numbers
            text={String(m()?.done ?? 24)}
            unit={`/${m()?.all ?? 44}`}
            detail={m()?.name ?? 'done'}
            selected={picked()}
            onSelect={setPicked}
          />
          <Text role="small" tone="muted">
            {m() ? `${m()?.name}: ${m()?.says}` : 'A milestone for each arc: tap one'}
          </Text>
          <Row gap={16}>
            <Ring label="Mobile onboarding, 81 %" hue="teal" parts={parts(35, 2, 2, 4)} arcs={[]} text="81" unit="%" />
            <Ring label="Step 5 of 6" size={72} hue="purple" parts={parts(4, 0, 1, 1)} text="5" unit="/6" />
            <Ring label="Nothing done yet" size={40} parts={parts(0, 0, 0, 5)} />
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
