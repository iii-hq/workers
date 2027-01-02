import { createEffect, createList, EmptyState, iii, List, ListRow, Page, Row, Timestamp } from '@iii-dev/native-ui'
import type { Message, ThreadItem } from '../api'
import { newIcon } from '../drawn'
import { lineOf } from '../names'
import { Count, type Counted, counted, firstName, Lead, type Look, lookOfPerson } from '../parts'
import { refresh, threads } from '../state'

interface Line extends Look, Counted {
  key: string
  conversation: string
  title: string
  subtitle: string
  at: number
}

const words = (m: Message) => (m.deleted ? 'Deleted message' : lineOf(m))
const who = (m: Message) => (m.mine ? 'You' : firstName(m.person.display_name))
const unread = (t: ThreadItem) => t.message.replies?.unread ?? 0

const line = (t: ThreadItem): Line => ({
  key: t.message.id,
  conversation: t.conversation,
  // Who began it.
  ...lookOfPerson(t.message.person),
  ...counted(unread(t), 'new'),
  title: words(t.message),
  subtitle: `${t.kind === 'direct' ? t.title : `#${t.title}`} · ${who(t.last)}: ${words(t.last)}`,
  at: t.message.replies?.last_at ?? t.last.at,
})

/** The threads the person began, answered in or is named in: the ones with something new first. */
export function ThreadsPage() {
  const list = createList<Line>({ key: 'key' })
  createEffect(() => {
    const all = threads()
    list.set([...all.filter((t) => unread(t) > 0), ...all.filter((t) => unread(t) === 0)].map(line))
  })
  return (
    <Page testTag="threads-page" title="Threads">
      <List
        testTag="threads"
        weight={1}
        source={list}
        onRefresh={() => void refresh()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              titleLines={2}
              subtitle={row.subtitle}
              leading={<Lead row={row} />}
              onPress={(item: Line) =>
                void iii.nav.push('thread', { conversation: item.conversation, message: item.key })
              }
              trailing={
                <Row gap={8} align="center">
                  <Timestamp at={row.at} style="short" role="codeSmall" tone="faint" />
                  <Count row={row} />
                </Row>
              }
            />
          ),
        ]}
        empty={
          <EmptyState
            icon={newIcon('message-square-text', 'message-square')}
            title="No threads yet"
            description="The ones you begin, answer in or are named in show here."
          />
        }
      />
    </Page>
  )
}
