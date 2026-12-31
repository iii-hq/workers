/**
 * What the Chat shows where a ticket was made or moved, whichever agent did it: the ticket in its column, with what has
 * to be true for it to be done. A press on another column moves it, as the person. It is the card that the iii app
 * draws by itself for a ticket's key (projects/get-started, §4b), so that a ticket looks the same whoever shows it.
 * Several of one answer are a list.
 */

import {
  Button,
  Checkbox,
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineMessage,
  For,
  Head,
  Icon,
  iii,
  ListRow,
  on,
  onCleanup,
  Places,
  Row,
  Show,
  Text,
  useMessage,
} from '@iii-dev/native-ui'
import { type Column as BoardColumn, kanban, listen } from './api'
import { latest, placeName, placesOf, type Told, toldBy, toldOf, whose, words } from './told'

/** The criteria and the tickets drawn: a message is 480 dp tall at the most. */
const CRITERIA = 5
const ROWS = 6
/** The second click of a double one comes by then. As long as a card of the app's own waits once it changed. */
const AGAIN_BY = 700

const openTicket = (t: Told) => iii.nav.push('ticket', { key: t.key })

/** The board's columns, asked for once by all of them. */
const [columns, setColumns] = createSignal<readonly BoardColumn[]>([])
let asked = false
function askColumns() {
  if (asked) return
  asked = true
  kanban.config().then(
    (c) => setColumns(c.columns),
    // The usual ones stay: a ticket is shown without the board too.
    () => {
      asked = false
    },
  )
}

const failed = (err: unknown) => iii.ui.toast(err instanceof Error ? err.message : String(err), 'error')

/** One ticket. `props.told` is what the calls said; the board says how it is now. */
function One(props: { told: Told }) {
  const [now, setNow] = createSignal<Told | null>(null)
  const id = props.told.id
  // What the calls said last, until the board answered.
  const t = () => now() ?? props.told
  let reads = 0
  const read = async () => {
    const mine = ++reads
    try {
      const ticket = toldOf(await kanban.ticket(id))
      if (ticket && mine === reads) setNow(ticket)
    } catch {
      // The board can't be asked: what the calls said is still true of then.
    }
  }
  const stop = listen((e) => {
    if (e.ticket?.id === id) read()
  })
  onCleanup(stop)
  stop.ready.then(read)
  askColumns()

  const places = createMemo(() => placesOf(columns(), t().status))
  const at = () => places().findIndex((c) => c.id === t().status)
  // A ticket that leaves a column of its own takes it away, and the others share the width: another one is under the
  // pointer. They take no press until a double click is over.
  const [rests, setRests] = createSignal(false)
  let rested: ReturnType<typeof setTimeout> | undefined
  const shown = createMemo(() =>
    places()
      .map((c) => c.id)
      .join(),
  )
  createEffect(
    on(
      shown,
      () => {
        setRests(true)
        clearTimeout(rested)
        rested = setTimeout(() => setRests(false), AGAIN_BY)
      },
      { defer: true },
    ),
  )
  onCleanup(() => clearTimeout(rested))
  const move = async (index: number) => {
    const to = places()[index]
    if (!to || to.id === t().status || rests()) return
    const mine = ++reads
    try {
      const moved = toldOf(await kanban.move(id, to.id))
      if (moved && mine === reads) setNow(moved)
    } catch (err) {
      failed(err)
    }
  }
  const tick = async (criterion: string, met: boolean) => {
    try {
      await kanban.criterion(id, criterion, met)
    } catch (err) {
      failed(err)
    }
    await read()
  }
  const all = () => t().criteria ?? []
  const met = () => all().filter((c) => c.met).length
  const titles = () => places().map((c) => c.label)
  const paper = () => [
    <Text role="title" maxLines={3} testTag="title">
      {t().title}
    </Text>,
    <Row gap={5} align="center">
      <Show when={whose(t().assignee)}>
        {(name) => (
          <Row gap={5} align="center" weight={1}>
            <Icon name="user-round" size={13} />
            <Text role="small" maxLines={1} testTag="whose">
              {name()}
            </Text>
          </Row>
        )}
      </Show>
      <Show when={all().length}>
        <Text role="small" maxLines={1} testTag="met">
          {met()} of {all().length}
        </Text>
      </Show>
    </Row>,
  ]
  return (
    <Column gap={0}>
      <Head code={t().key} testTag="head" onPress={() => openTicket(t())}>
        <Show when={t().deleted}>
          <Text role="small" tone="muted">
            Deleted
          </Text>
        </Show>
      </Head>
      <Column padding={[0, 14, 14, 14]}>
        <Show
          when={t().deleted}
          fallback={
            <Places titles={titles()} at={at()} testTag="places" onSelect={rests() ? undefined : move}>
              {paper()}
            </Places>
          }
        >
          <Places titles={titles()} at={at()} testTag="places">
            {paper()}
          </Places>
        </Show>
      </Column>
      <Show when={all().length}>
        <Column padding={[0, 14, 10, 14]} gap={0} testTag="criteria">
          <For each={all().slice(0, CRITERIA)}>
            {(c) => (
              <Row gap={12} align="center" padding={[8, 0]}>
                <Checkbox checked={c.met} a11yLabel={c.text} onChange={(on: boolean) => tick(c.id, on)} />
                <Text weight={1} maxLines={2} tone={c.met ? 'muted' : 'default'}>
                  {c.text}
                </Text>
              </Row>
            )}
          </For>
          <Show when={all().length > CRITERIA}>
            <Button kind="ghost" small onPress={() => openTicket(t())}>
              {`And ${all().length - CRITERIA} more`}
            </Button>
          </Show>
        </Column>
      </Show>
    </Column>
  )
}

export const ticket = defineMessage({
  id: 'ticket',
  of: ['kanban::ticket::create', 'kanban::ticket::move'],
  reads: ['kanban::ticket::get', 'kanban::config::info'],
  params: ({ output }) => toldBy(output),
  text: words,
  view: () => {
    const m = useMessage<typeof ticket>()
    const tickets = createMemo(() => latest(m.items()))
    return (
      <Show when={tickets().length > 1} fallback={<One told={tickets()[0]} />}>
        <Column gap={0} padding={[0, 0, 6, 0]}>
          <Head code={`${tickets().length} tickets`} />
          <For each={tickets().slice(0, ROWS)}>
            {(t) => (
              <ListRow
                title={t.title}
                subtitle={`${t.key}, ${placeName(columns(), t.status)}`}
                onPress={() => openTicket(t)}
              />
            )}
          </For>
          <Show when={tickets().length > ROWS}>
            <Text role="small" tone="muted" padding={[6, 14, 8, 14]}>
              {`And ${tickets().length - ROWS} more`}
            </Text>
          </Show>
        </Column>
      </Show>
    )
  },
})
