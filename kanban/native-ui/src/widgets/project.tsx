/**
 * The project a conversation works on, in its Context: a pile of tickets for each milestone, filled as they get done,
 * and the ticket it is on. The board knows it from the changes the conversation made (kanban/src/session_project.rs),
 * and everything here is in that answer: the widget asks for nothing by itself.
 */

import {
  Band,
  Blocks,
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineWidget,
  For,
  onCleanup,
  Row,
  Show,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { openTicket, tell } from '../actions'
import { justChanged } from '../rest'
import {
  APART,
  across,
  blocksOf,
  EDGE,
  endsSaid,
  FIGURE,
  farSaid,
  inView,
  type Known,
  MINUTE,
  nowSaid,
  type OnTicket,
  type Pile,
  placeSaid,
} from '../session'
import { now, setNow, switchBoard } from '../state'

function ProjectView() {
  const w = useWidget<typeof project>()
  const known = () => w.known() as unknown as Known
  /** The one the person looks at instead, while the conversation is on the same as when they chose it. */
  const [chosen, setChosen] = createSignal<{ id: string; on: string } | null>(null)
  const all = () => [known().project, ...(known().more ?? [])]
  const p = createMemo(() => {
    const c = chosen()
    return (c && c.on === known().project.id && all().find((one) => one.id === c.id)) || known().project
  })
  /** The one a press goes to: each in turn, and the first again after the last. */
  const next = () => {
    const at = all().indexOf(p()) + 1
    return all()[at] ?? all()[0]
  }
  const rest = () => all().length - 2
  createEffect(() => {
    // Only "Now, just begun" and "Just done" are about the time.
    if (!p().ticket) return
    setNow(Date.now())
    const timer = setInterval(() => setNow(Date.now()), MINUTE / 2)
    onCleanup(() => clearInterval(timer))
  })

  const width = () => w.box().w - 2 * EDGE
  const view = createMemo(() => inView(p(), width()))
  /** With no milestones all of it is one pile. */
  const piles = (): Pile[] => (view().piles.length ? view().piles : [p().counts])
  const columns = () => {
    const n = piles().length
    return across(Math.max(...piles().map((m) => m.total)), (width() - APART * (n - 1)) / n)
  }
  const nameOf = (m: Pile) => m.name ?? (view().piles.length > 1 ? 'No milestone' : '')
  // "Also …" says the one before once it was pressed, and the ticket goes on to the next as the conversation does. They
  // stay buttons meanwhile: a press on what is none opens the board.
  const rests = justChanged(createMemo(() => `${p().id} ${next().id} ${p().ticket?.key}`))
  const look = () => {
    if (!rests()) setChosen({ id: next().id, on: known().project.id })
  }
  const open = (t: OnTicket) =>
    void tell(async () => {
      if (rests()) return
      await switchBoard(p().board === 'team' ? 'team' : 'local')
      await openTicket(t.key)
    })
  return (
    <Widget testTag="project">
      <Band>
        <Column padding={[0, EDGE]}>
          <Text testTag="name" role="title" maxLines={2}>
            {p().name}
          </Text>
          {/* One line while both fit. In a narrow pane, or with large letters, the day goes under the count. */}
          <Row align="end" justify="spaceBetween" gap={8} wrap>
            <Row align="end" gap={8}>
              <Text testTag="done" role="display" size={52}>
                {String(p().counts.done)}
              </Text>
              <Column align="start" padding={[0, 0, 7, 0]}>
                <Text role="strong" maxLines={1}>{`of ${p().counts.total} done`}</Text>
              </Column>
            </Row>
            <Show when={endsSaid(p(), known().today)}>
              {(words: () => string) => (
                <Column align="end" padding={[0, 0, 7, 0]}>
                  <Text testTag="ends" role="strong" maxLines={1}>
                    {words()}
                  </Text>
                </Column>
              )}
            </Show>
          </Row>
        </Column>
        <Row testTag="piles" align="end" gap={APART} padding={[12, EDGE, 14, EDGE]}>
          <For each={piles().map((_, i) => i)}>
            {(i) => {
              const m = () => piles()[i] ?? p().counts
              return (
                <Column weight={1}>
                  <Blocks
                    testTag={`pile-${i}`}
                    size="stack"
                    columns={columns()}
                    label={`${nameOf(m()) || p().name}: ${m().done} of ${m().total} done`}
                    items={blocksOf(m())}
                  />
                  <Show when={nameOf(m())}>
                    <Column padding={[8, 0, 0, 0]}>
                      <Text testTag={`pile-name-${i}`} role="strong" maxLines={1}>
                        {nameOf(m())}
                      </Text>
                      <Text testTag={`pile-far-${i}`} role="small" tone="default" maxLines={1}>
                        {farSaid(m())}
                      </Text>
                    </Column>
                  </Show>
                </Column>
              )
            }}
          </For>
        </Row>
        <Show when={placeSaid(p(), view().from, view().piles)}>
          {(words: () => string) => (
            <Column padding={[0, EDGE, 14, EDGE]}>
              <Text testTag="which" role="small" tone="muted">
                {words()}
              </Text>
            </Column>
          )}
        </Show>
        <Show when={rest() >= 0}>
          <Text testTag="others" role="small" tone="muted" maxLines={1} padding={[0, EDGE, 14, EDGE]} onPress={look}>
            {`Also ${next().name}${rest() ? ` and ${rest()} more` : ''}`}
          </Text>
        </Show>
        <Show when={p().ticket}>
          {(t: () => OnTicket) => (
            <Band
              testTag="ticket"
              a11yLabel={`${nowSaid(t(), now())}: ${t().title}, ${t().key}. Open it`}
              onPress={() => open(t())}
            >
              <Row gap={12} padding={[11, EDGE]}>
                <Blocks label="" size="stack" columns={1} width={14} items={FIGURE as never} />
                <Column weight={1}>
                  <Text testTag="ticket-now" role="small" tone="default">
                    {nowSaid(t(), now())}
                  </Text>
                  <Text testTag="ticket-title" role="strong" maxLines={1}>
                    {t().title}
                  </Text>
                </Column>
                <Text testTag="ticket-key" role="idSmall" tone="default">
                  {t().key}
                </Text>
              </Row>
            </Band>
          )}
        </Show>
      </Band>
    </Widget>
  )
}

export const project = defineWidget({
  title: 'The project',
  icon: 'columns-2',
  blurb: 'The project this conversation works on: what is done, what is left, and the ticket it is on.',
  places: ['context'],
  context: { of: 'kanban::sessions::project', on: 'kanban::sessions::on-project-changed', pip: true },
  text: (known: Known) => {
    const { name, counts, ticket } = known.project
    const on = ticket ? ` ${ticket.stage === 'doing' ? 'Now' : 'Last'}: ${ticket.title}, ${ticket.key}.` : ''
    return `${name}: ${counts.done} of ${counts.total} tickets are done.${on}`
  },
  view: ProjectView,
})
