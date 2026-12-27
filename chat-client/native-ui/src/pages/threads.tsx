import {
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
import type { Message, ThreadItem } from '../api'
import { refresh, threads } from '../state'

interface Line {
  key: string
  conversation: string
  title: string
  subtitle: string
  at: number
  count: string
  hasCount: boolean
}

const words = (m: Message) => (m.deleted ? 'Deleted message' : m.text.replace(/\s+/g, ' ') || (m.files[0]?.name ?? ''))
const who = (m: Message) => (m.mine ? 'You' : m.person.display_name)
const unread = (t: ThreadItem) => t.message.replies?.unread ?? 0

const line = (t: ThreadItem): Line => ({
  key: t.message.id,
  conversation: t.conversation,
  title: `${who(t.message)}: ${words(t.message)}`,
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
        dividers
        source={list}
        onRefresh={() => void refresh()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              titleLines={2}
              subtitle={row.subtitle}
              onPress={(item: Line) =>
                void iii.nav.push('thread', { conversation: item.conversation, message: item.key })
              }
              trailing={
                <Row gap={8} align="center">
                  <Timestamp at={row.at} style="short" role="micro" tone="muted" />
                  <Badge visible={row.hasCount} variant="accent" text={row.count} />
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
