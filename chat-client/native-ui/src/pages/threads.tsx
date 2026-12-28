import {
  Avatar,
  Badge,
  createEffect,
  createList,
  EmptyState,
  iii,
  List,
  ListRow,
  Page,
  Row,
  Timestamp,
} from '@iii-dev/native-ui'
import { plain } from '../../../ui/src/plain'
import type { Message, ThreadItem } from '../api'
import { firstName, LEAD } from '../parts'
import { refresh, threads } from '../state'

interface Line {
  key: string
  conversation: string
  /** Who began it. */
  who: string
  title: string
  subtitle: string
  at: number
  count: string
  hasCount: boolean
}

const words = (m: Message) => (m.deleted ? 'Deleted message' : plain(m.text) || (m.files[0]?.name ?? ''))
const who = (m: Message) => (m.mine ? 'You' : firstName(m.person.display_name))
const unread = (t: ThreadItem) => t.message.replies?.unread ?? 0

const line = (t: ThreadItem): Line => ({
  key: t.message.id,
  conversation: t.conversation,
  who: t.message.person.display_name,
  title: words(t.message),
  subtitle: `${t.kind === 'direct' ? t.title : `#${t.title}`} · ${who(t.last)}: ${words(t.last)}`,
  at: t.message.replies?.last_at ?? t.last.at,
  count: String(unread(t)),
  hasCount: unread(t) > 0,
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
              leading={<Avatar name={row.who} size={LEAD} />}
              onPress={(item: Line) =>
                void iii.nav.push('thread', { conversation: item.conversation, message: item.key })
              }
              trailing={
                <Row gap={8} align="center">
                  <Badge visible={row.hasCount} text={row.count} />
                  <Timestamp at={row.at} style="short" role="small" tone="faint" />
                </Row>
              }
            />
          ),
        ]}
        empty={
          <EmptyState
            icon="message-square"
            title="No threads yet"
            description="The ones you begin, answer in or are named in show here."
          />
        }
      />
    </Page>
  )
}
