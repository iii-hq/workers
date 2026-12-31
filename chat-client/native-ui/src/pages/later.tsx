/** What the person comes back to: messages they saved, and reminders. Only they see it. */
import {
  type Bound,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  IconButton,
  type IconName,
  iii,
  onCleanup,
  Page,
  Row,
} from '@iii-dev/native-ui'
import { bringBack, firstName, laterPlace, laterWords } from '../../../ui/src/telling'
import type { Later as Answer, LaterItem } from '../api'
import { act, call, hear, touches } from '../api'
import { type Line, Lines, line, part, Tabs } from '../lines'
import { showAt } from '../links'
import { More, NoRows, paged } from '../paged'
import { useRemind } from '../remind'
import { people } from '../state'
import { place } from '../when'

/** "Tomorrow at 9:00 · Caio, direct message", "Due 14:00 · Reminder to yourself" */
function under(it: LaterItem): string {
  const where = laterPlace(it)
  const of = it.person
    ? [firstName(it.person.display_name), where].filter(Boolean).join(', ')
    : it.gone
      ? where
      : 'Reminder to yourself'
  return [it.says, of].filter(Boolean).join(' · ')
}

export function LaterPage() {
  const [tab, setTab] = createSignal(0)
  const isDone = () => tab() === 1
  const found = paged<LaterItem, Answer>(
    'saved::list',
    () => ({ done: isDone(), ...place() }),
    (a) => a.items,
    50,
  )
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  const { remind, sheet } = useRemind()
  createEffect(() => {
    const drawn = (all: readonly LaterItem[]) =>
      all.map((it) =>
        line(it.id, laterWords(it, people()), {
          subtitle: under(it),
          subtitleTone: it.due && !it.done ? 'warning' : 'faint',
          who: it.person?.display_name ?? '',
          icon: it.person ? null : it.gone ? 'flag' : 'timer',
          to: { conversation: it.conversation ?? '' },
        }),
      )
    const all = found.items() ?? []
    const due = all.filter((it) => it.due && !it.done)
    const next = all.filter((it) => !it.due || it.done)
    list.set(due.length > 0 ? [...part('Due', drawn(due)), ...part('Next', drawn(next))] : drawn(next))
  })
  onCleanup(
    hear((event) => {
      if (event.type === 'reminded') void found.again()
      if (event.type === 'personal' && touches(event.keys, 'saved:', 'remind:')) void found.again()
      if (event.type === 'messages' && event.messages.some((m) => list.get(m.id))) void found.again()
    }),
  )
  const find = (row: Line) => found.items()?.find((it) => it.id === row.key)

  /** Does it, and offers to take it back. */
  const doing = (says: string, what: () => Promise<unknown>, undo: () => Promise<unknown>) =>
    act(async () => {
      await what()
      if (await iii.ui.toast(says, { action: 'Undo' })) await undo()
    })
  const mark = (it: LaterItem) => {
    const to = (done: boolean) => () => call('reminder::done', { id: it.id, done })
    return doing(it.done ? 'Back in To do' : 'Done', to(!it.done), to(it.done))
  }
  const remove = (it: LaterItem) =>
    doing(
      'Removed',
      () => call('saved::set', { message: it.id, on: false }),
      async () => {
        for (const { name, payload } of bringBack(it)) await call(name, payload)
      },
    )
  const open = (row: Line) => {
    const m = find(row)?.message
    if (m) showAt({ conversation: m.conversation, message: m.id, thread: m.thread })
  }
  const menu = async (row: Line) => {
    const it = find(row)
    if (!it) return
    const entries: { label: string; icon: IconName; destructive?: boolean; run: () => unknown }[] = [
      ...(it.gone || it.done
        ? []
        : [{ label: 'Remind me…', icon: 'timer' as const, run: () => remind(it, laterWords(it, people())) }]),
      ...(it.saved !== null && it.reminder !== null && !it.done
        ? [
            {
              label: 'Remove the reminder',
              icon: 'x' as const,
              run: () => act(() => call('reminder::done', { id: it.id, remove: true })),
            },
          ]
        : []),
      { label: 'Remove', icon: 'trash-2', destructive: true, run: () => remove(it) },
    ]
    const which = await iii.ui.actionMenu(null, { actions: entries.map(({ run: _, ...a }) => a) })
    await entries[which]?.run()
  }
  const check = (row: Line) => {
    const it = find(row)
    if (it) void mark(it)
  }
  return (
    <Page
      testTag="later-page"
      title="Later"
      top={
        <Tabs of={[{ label: 'To do', count: found.first()?.todo }, { label: 'Done' }]} at={tab()} onSelect={setTab} />
      }
    >
      <Lines
        testTag="later"
        source={list}
        onOpen={open}
        onHold={(row) => void menu(row)}
        onRefresh={() => void found.again()}
        trailing={(_row: Bound<Line>) => (
          <Row gap={0} align="center">
            <IconButton
              icon={isDone() ? 'undo-2' : 'check'}
              label={isDone() ? 'Back to To do' : 'Done'}
              size={36}
              onPress={check}
            />
            <IconButton icon="ellipsis" label="More" size={36} tone="faint" onPress={(row: Line) => void menu(row)} />
          </Row>
        )}
        footer={<More of={found} />}
        empty={
          <NoRows of={found}>
            <EmptyState
              testTag="nothing"
              icon="flag"
              title={isDone() ? 'Nothing done yet' : 'Nothing to do'}
              description={
                isDone()
                  ? 'What you mark as done stands here.'
                  : 'Save a message from its menu, or let it remind you. Only you see this.'
              }
            />
          </NoRows>
        }
      />
      {sheet()}
    </Page>
  )
}
