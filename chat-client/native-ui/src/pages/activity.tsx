/** What happened around the person: who named them, answered them, reacted, or wrote one of their words. */
import {
  createEffect,
  createList,
  createSignal,
  EmptyState,
  on,
  onCleanup,
  Page,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { did, firstName } from '../../../ui/src/telling'
import type { ActivityItem, Activity as Answer } from '../api'
import { call, hear, touches } from '../api'
import { type Line, Lines, line, part, Tabs } from '../lines'
import { showAt } from '../links'
import { lineOf } from '../names'
import { More, NoRows, paged } from '../paged'
import { activity } from '../state'

const TABS = [
  {
    label: 'All',
    which: 'all',
    nothing:
      'When somebody names you, answers in your threads, reacts to what you wrote or writes one of your keywords, it stands here.',
  },
  {
    label: 'Mentions',
    which: 'mentions',
    nothing: 'When somebody names you or writes one of your words, it stands here.',
  },
  { label: 'Reactions', which: 'reactions', nothing: 'When somebody reacts to what you wrote, it stands here.' },
]

const keyOf = (it: ActivityItem) => `${it.kind === 'reaction' ? 'reaction' : 'said'} ${it.message.id}`

export function ActivityPage() {
  const [tab, setTab] = createSignal(0)
  const found = paged<ActivityItem, Answer>(
    'activity::list',
    () => ({ which: TABS[tab()].which }),
    (a) => a.items,
    30,
  )
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  /** What was new when it was shown stays so until the page closes, though the count is gone at once. */
  const fresh = new Set<string>()
  createEffect(() => {
    const all = found.items() ?? []
    for (const it of all) if (it.new) fresh.add(`${keyOf(it)} ${it.at}`)
    const isNew = (it: ActivityItem) => fresh.has(`${keyOf(it)} ${it.at}`)
    const drawn = (of: ActivityItem[]) =>
      of.map((it) =>
        line(keyOf(it), lineOf(it.message), {
          subtitle: `${firstName(it.people[0].display_name)} ${did(it)}`,
          who: it.people[0].display_name,
          at: it.at,
          to: { conversation: it.message.conversation, message: it.message.id, thread: it.message.thread ?? undefined },
        }),
      )
    const [now, before] = [drawn(all.filter(isNew)), drawn(all.filter((it) => !isNew(it)))]
    list.set(
      now.length > 0 && before.length > 0 ? [...part('New', now), ...part('Earlier', before)] : [...now, ...before],
    )
  })
  createEffect(
    on(found.first, (first) => {
      if (first && first.new > 0) void call('activity::seen', { at: Date.now() }).catch(() => {})
    }),
  )
  // Only what makes it more: that it was seen is known here.
  createEffect(
    on(activity, (count, before) => {
      if (count > (before ?? count)) void untrack(found.again)
      return count
    }),
  )
  onCleanup(
    hear((event) => {
      if (event.type === 'personal' && touches(event.keys, 'prefs')) void found.again()
    }),
  )
  return (
    <Page testTag="activity-page" title="Activity" top={<Tabs of={TABS} at={tab()} onSelect={setTab} />}>
      <Lines
        testTag="activity"
        source={list}
        onOpen={({ to }) => to.message && showAt({ ...to, message: to.message })}
        onRefresh={() => void found.again()}
        footer={
          <More of={found}>
            <Text role="small" tone="faint" visible={!found.hasMore()} text="That is all of the last 30 days." />
          </More>
        }
        empty={
          <NoRows of={found}>
            <EmptyState testTag="nothing" icon="bell" title="Nothing yet" description={TABS[tab()].nothing} />
          </NoRows>
        }
      />
    </Page>
  )
}
