/** What happened around the person: who named them, answered them, reacted, or wrote one of their words. */

import { EmptyState } from '@iii-dev/console-ui'
import { Bell } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { type ActivityItem, type Activity as Answer, touches } from '../api'
import { Avatar, useWhen } from '../bits'
import { Hit, Hits } from '../hit'
import { useChat } from '../model'
import { Loading, NotRead, NotReadAgain, ShowMore, usePages } from '../pages'
import { useScreen } from '../screen'
import { did, wordsOf } from '../telling'
import { Panel, PanelTabs } from './panel'

const TABS = [
  { id: 'all', label: 'All' },
  { id: 'mentions', label: 'Mentions' },
  { id: 'reactions', label: 'Reactions' },
] as const
type Tab = (typeof TABS)[number]['id']

const NOTHING: Record<Tab, string> = {
  all: 'When somebody names you, answers in your threads, reacts to what you wrote or writes one of your keywords, it stands here.',
  mentions: 'When somebody names you or everyone, or writes one of your keywords, it stands here.',
  reactions: 'When somebody reacts to what you wrote, it stands here.',
}

const items = (answer: Answer) => answer.items
const keyOf = (it: ActivityItem) => `${it.kind === 'reaction' ? 'reaction' : 'said'} ${it.message.id}`

export function Activity({ onClose }: { onClose: () => void }) {
  const { model, people, openConversation, openThread } = useScreen()
  const when = useWhen()
  const [tab, setTab] = useState<Tab>('all')
  const [opened, setOpened] = useState<string | null>(null)
  const list = usePages('activity::list', { which: tab }, items, 30)
  /** What was new when it was shown stays marked until the view closes, though the count is gone at once. */
  const fresh = useRef(new Set<string>())
  for (const it of list.items ?? []) if (it.new) fresh.current.add(`${keyOf(it)} ${it.at}`)

  const { again } = list
  const latest = useRef(again)
  latest.current = again
  const count = useChat(model, (s) => s.activity)
  const known = useRef(count)
  useEffect(() => {
    // Only what makes it more: that it was seen is known here.
    if (count > known.current) void latest.current()
    known.current = count
  }, [count])
  useEffect(() => model.onPersonal((keys) => touches(keys, 'prefs') && void latest.current()), [model])
  const newest = list.items?.[0]?.at
  const news = list.first?.new ?? 0
  useEffect(() => {
    // The other tabs do not show all that is new, but who looks at one looks at Activity.
    if (newest && news > 0) void model.call('activity::seen', { at: Date.now() }).catch(() => {})
  }, [model, newest, news])

  const open = (it: ActivityItem) => {
    const { id, conversation, thread } = it.message
    setOpened(keyOf(it))
    openConversation(conversation, thread ?? id, !thread)
    if (thread) openThread(thread)
  }
  const waits = list.asked?.which !== tab
  return (
    <Panel flush onClose={onClose} tabs={<PanelTabs onChange={setTab} tabs={TABS} value={tab} />} title="Activity">
      <div className="tc-panel">
        {list.error && list.items ? <NotReadAgain error={list.error} onAgain={() => void again()} /> : null}
        {waits && list.error === null ? (
          <Loading />
        ) : !list.items ? (
          <NotRead error={list.error ?? ''} onAgain={() => void again()} title="This could not be read" />
        ) : list.items.length === 0 ? (
          <EmptyState compact description={NOTHING[tab]} icon={Bell} title="Nothing yet" />
        ) : (
          <Hits label="Activity">
            {list.items.map((it) => {
              const [person] = it.people
              const isFresh = fresh.current.has(`${keyOf(it)} ${it.at}`)
              return (
                <Hit
                  at={when.short(it.at)}
                  fresh={isFresh}
                  glyph={<Avatar person={person} />}
                  key={keyOf(it)}
                  onOpen={() => open(it)}
                  selected={opened === keyOf(it)}
                  strong={isFresh}
                  text={wordsOf(it.message, people)}
                  where={did(it)}
                  who={person.display_name}
                />
              )
            })}
            <ShowMore of={list} />
            {list.hasMore ? null : <p className="tc-panel__faint tc-under">That is all of the last 30 days.</p>}
          </Hits>
        )}
      </div>
    </Panel>
  )
}
