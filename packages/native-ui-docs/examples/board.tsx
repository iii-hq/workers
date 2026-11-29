/**
 * A kanban board: tickets from `iii.call`, one List per lane inside Lanes,
 * drag and drop between them (or a tap and an action menu), each move saved through the worker.
 */
import {
  Badge,
  batch,
  Card,
  Column,
  createList,
  createSignal,
  defineApp,
  type Hue,
  iii,
  Lanes,
  List,
  type ListSource,
  type NodeRef,
  onMount,
  Page,
  Row,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'

interface Ticket {
  id: string
  title: string
  lane: number
  hue: Hue
  points: number
  /** Formatted here: the host does not format. */
  estimate: string
}

const LANES = ['Todo', 'Doing', 'Done']

function Root() {
  const lanes: ListSource<Ticket>[] = LANES.map(() => createList<Ticket>({ key: 'id' }))
  const refs: (NodeRef | undefined)[] = []
  const [loading, setLoading] = createSignal(true)
  const [selected, setSelected] = createSignal(0)

  onMount(async () => {
    const { tickets } = await iii.call<{ tickets: Omit<Ticket, 'estimate'>[] }>('docs::tickets::list')
    batch(() => {
      for (const [i, list] of lanes.entries()) {
        list.set(
          tickets
            .filter((t) => t.lane === i)
            .map((t) => ({ ...t, estimate: `${t.points} pt${t.points === 1 ? '' : 's'}` })),
        )
      }
      setLoading(false)
    })
  })

  /** Moves the ticket on screen at once, then saves; puts it back if the worker refuses. */
  const move = async (ticket: Ticket, from: number, to: number, index: number) => {
    batch(() => {
      lanes[from].remove(ticket.id)
      lanes[to].splice(index, 0, { ...ticket, lane: to })
    })
    try {
      await iii.call('docs::tickets::move', { id: ticket.id, lane: to, index })
      if (from !== to) iii.ui.toast(`${ticket.id} moved to ${LANES[to]}`, 'success')
    } catch (err) {
      batch(() => {
        lanes[to].remove(ticket.id)
        lanes[from].splice(0, 0, ticket)
      })
      iii.ui.toast(`Could not move ${ticket.id}: ${(err as Error).message}`, 'error')
    }
  }

  const onDrop = (to: number) => (key: string | number, index: number, source: NodeRef | null) => {
    const from = source ? refs.indexOf(source) : -1
    const ticket = from < 0 ? undefined : lanes[from].get(key)
    if (ticket) void move(ticket, from, to, index)
  }

  const menu = async (ticket: Ticket) => {
    const others = LANES.map((_, i) => i).filter((i) => i !== ticket.lane)
    const picked = await iii.ui.actionMenu(null, {
      title: ticket.id,
      actions: others.map((i) => ({ label: `Move to ${LANES[i]}`, icon: 'arrow-right' })),
    })
    if (picked >= 0) void move(ticket, ticket.lane, others[picked], 0)
  }

  return (
    <Page title="Board" subtitle="Long press to drag, tap for a menu">
      <Show
        when={!loading()}
        fallback={
          <Column weight={1} align="center" justify="center">
            <Spinner />
          </Column>
        }
      >
        <Lanes
          weight={1}
          titles={LANES}
          counts={lanes.map((l) => String(l.items().length))}
          selected={selected()}
          onSelect={setSelected}
          laneWidth={260}
        >
          {lanes.map((source, i) => (
            <List
              ref={(node) => {
                refs[i] = node
              }}
              source={source}
              gap={8}
              contentPadding={[8, 12]}
              dragGroup="board"
              onDrop={onDrop(i)}
              empty={
                <Text role="small" tone="faint" padding={16} align="center">
                  Drop a ticket here
                </Text>
              }
              templates={[
                (row) => (
                  <Card gap={6} onPress={(ticket: Ticket) => void menu(ticket)}>
                    <Row gap={6} align="center">
                      <Text role="idSmall" tone="muted" weight={1}>
                        {row.id}
                      </Text>
                      <Badge hue={row.hue}>{row.estimate}</Badge>
                    </Row>
                    <Text>{row.title}</Text>
                  </Card>
                ),
              ]}
            />
          ))}
        </Lanes>
      </Show>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
