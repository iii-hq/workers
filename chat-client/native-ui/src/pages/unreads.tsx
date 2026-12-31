/** What the person did not read, of all their conversations, one below the other. */
import {
  Avatar,
  Badge,
  Button,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  type IconName,
  iii,
  List,
  ListRow,
  on,
  onCleanup,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { oneAtATime } from '../../../ui/src/reads'
import { wordsOf } from '../../../ui/src/telling'
import { changed, follow, marked, summary, type Unread } from '../../../ui/src/unreads'
import type { Unreads as Answer, Mark, Message } from '../api'
import { act, call, hear, say } from '../api'
import { openConversation, showAt } from '../links'
import { LEAD } from '../parts'
import { conversations, me, people } from '../state'

/** Messages of a conversation before and after "Show all". */
const FIRST = 10
const ALL = 200

interface Line {
  key: string
  /** 0: a conversation, 1: a message in it, 2: "Show all". */
  kind: 0 | 1 | 2
  /** Its conversation. */
  of: string
  title: string
  subtitle: string
  who: string
  icon: IconName | null
  shape: 'circle' | 'rounded'
  at: number
  expanded: boolean
  count: string
  unread: boolean
}

const EMPTY: Line = {
  key: '',
  kind: 0,
  of: '',
  title: '',
  subtitle: '',
  who: '',
  icon: null,
  shape: 'rounded',
  at: 0,
  expanded: false,
  count: '',
  unread: false,
}

function head({ conversation: c, read }: Unread, expanded: boolean): Line {
  const alone = c.kind === 'direct' && c.people.filter((p) => p.name !== me()?.name).length <= 1
  return {
    ...EMPTY,
    key: c.id,
    of: c.id,
    title: c.title,
    subtitle: read ? 'Marked as read' : '',
    who: alone ? c.title : '',
    icon: alone ? null : c.kind === 'direct' ? 'users' : c.kind === 'private' ? 'lock' : 'hash',
    shape: c.kind === 'direct' ? 'circle' : 'rounded',
    expanded,
    count: String(c.unread),
    unread: !read,
  }
}

const said = (m: Message): Line => ({
  ...EMPTY,
  key: `${m.conversation} ${m.id}`,
  kind: 1,
  of: m.conversation,
  title: m.deleted ? 'This message was deleted' : wordsOf(m, people()),
  subtitle: m.happened
    ? `${m.person.display_name} ${m.happened}`
    : `${m.person.display_name}${m.thread ? ' · answered in a thread' : ''}`,
  who: m.person.display_name,
  at: m.at,
})

export function UnreadsPage() {
  const [all, setAll] = createSignal<readonly Unread[] | null>(null)
  const [more, setMore] = createSignal(0)
  const [error, setError] = createSignal<string | null>(null)
  /** What the person opened or closed; else what is unread is open. */
  const [turned, setTurned] = createSignal<ReadonlyMap<string, boolean>>(new Map())
  const list = createList<Line>({ key: 'key', kind: 'kind' })
  const isOpen = (it: Unread) => turned().get(it.conversation.id) ?? !it.read
  createEffect(() =>
    list.set(
      (all() ?? []).flatMap((it) => {
        const expanded = isOpen(it)
        const messages = it.whole ? it.messages : it.messages.slice(0, FIRST)
        const total = it.messages.length + it.more
        return [
          head(it, expanded),
          ...(expanded ? messages.map(said) : []),
          ...(expanded && !it.read && total > messages.length
            ? [
                {
                  ...EMPTY,
                  key: `all ${it.conversation.id}`,
                  kind: 2 as const,
                  of: it.conversation.id,
                  title: total > ALL ? `Show the first ${ALL} of ${total}` : `Show all ${total}`,
                },
              ]
            : []),
        ]
      }),
    ),
  )
  const read = oneAtATime(async () => {
    try {
      const now = await call<Answer>('unread::list')
      setAll((was) => follow(was ?? [], now))
      setMore(now.more)
      setError(null)
    } catch (e) {
      setError(say(e))
    }
  })
  // Whatever is read or comes in changes one of these.
  const signs = () =>
    conversations()
      .map((c) => (c.muted ? '' : `${c.id} ${c.unread} ${c.seen}`))
      .join()
  createEffect(on(signs, () => void read()))
  onCleanup(
    hear((event) => {
      if (event.type === 'messages') setAll((was) => was && changed(was, event.messages, event.gone))
      if (event.type === 'reload') void read()
    }),
  )
  const find = (id: string) => all()?.find((it) => it.conversation.id === id)
  const turn = (ids: readonly string[], to?: boolean) =>
    setTurned((was) => {
      const next = new Map(was)
      for (const id of ids)
        if (to === undefined) next.delete(id)
        else next.set(id, to)
      return next
    })

  const mark = (which: readonly Unread[]) =>
    act(async () => {
      const marks = which.map((it) => ({ conversation: it.conversation.id, seq: it.last }))
      const ids = marks.map((m) => m.conversation)
      const count = which.reduce((sum, it) => sum + it.conversation.unread, 0)
      const { before } = await call<{ before: Mark[] }>('unread::mark', { marks })
      setAll((was) => was && marked(was, new Set(ids), before))
      turn(ids)
      const words = `${count} ${count === 1 ? 'message' : 'messages'} marked as read`
      if (!(await iii.ui.toast(words, { action: 'Undo' }))) return
      await call('unread::mark', { marks: before })
      setAll((was) => was?.map((it) => (ids.includes(it.conversation.id) ? { ...it, read: null } : it)) ?? null)
      void read()
    })
  const showAll = (id: string) =>
    act(async () => {
      const it = find(id)
      if (it && it.more === 0) {
        setAll((was) => was?.map((u) => (u === it ? { ...u, whole: true } : u)) ?? null)
        return
      }
      const [whole] = (await call<Answer>('unread::list', { conversation: id, limit: ALL })).conversations
      if (whole)
        setAll((was) => was?.map((u) => (u.conversation.id === id ? { ...whole, read: null, whole: true } : u)) ?? null)
    })
  const press = (row: Line) => {
    const it = find(row.of)
    if (row.kind === 0 && it) turn([row.of], !isOpen(it))
    if (row.kind === 2) void showAll(row.of)
    const m = row.kind === 1 && it?.messages.find((one) => `${row.of} ${one.id}` === row.key)
    if (m) showAt({ conversation: row.of, message: m.id, thread: m.thread })
  }
  const unread = () => (all() ?? []).filter((it) => !it.read)
  const count = () => unread().reduce((sum, it) => sum + it.conversation.unread, 0)
  return (
    <Page
      testTag="unreads-page"
      title="Unreads"
      subtitle={unread().length > 0 ? summary(count(), unread().length + more()) : null}
      actions={
        <Button testTag="mark-all" small kind="ghost" visible={unread().length > 0} onPress={() => void mark(unread())}>
          Mark all as read
        </Button>
      }
    >
      <List
        testTag="unreads"
        weight={1}
        source={list}
        onRefresh={() => void read()}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              expandable
              expanded={row.expanded}
              leading={<Avatar name={row.who} icon={row.icon} shape={row.shape} size={28} />}
              onPress={press}
              onLongPress={(item: Line) => openConversation(item.of)}
              trailing={
                <Row visible={row.unread} gap={4} align="center">
                  <Badge text={row.count} />
                  <Button
                    small
                    kind="ghost"
                    text="Mark as read"
                    onPress={(item: Line) => {
                      const it = find(item.of)
                      if (it) void mark([it])
                    }}
                  />
                </Row>
              }
            />
          ),
          (row) => (
            <ListRow
              depth={1}
              title={row.title}
              titleLines={3}
              subtitle={row.subtitle}
              leading={<Avatar name={row.who} size={LEAD - 8} />}
              onPress={press}
              trailing={<Timestamp at={row.at} style="short" role="small" tone="faint" />}
            />
          ),
          (row) => <ListRow depth={1} title={row.title} tone="muted" onPress={press} />,
        ]}
        footer={
          <Text
            role="small"
            tone={error() ? 'danger' : 'faint'}
            padding={[12, 16]}
            visible={all() !== null && (error() !== null || more() > 0)}
            text={
              error() ??
              `And ${more()} more ${more() === 1 ? 'conversation' : 'conversations'}: they stand here once these are read.`
            }
          />
        }
        empty={
          <Show
            when={all() !== null}
            fallback={
              <Show when={error() !== null} fallback={<Spinner padding={32} />}>
                <EmptyState
                  testTag="not-read"
                  icon="circle-alert"
                  title="This could not be read"
                  description={error() ?? ''}
                  actions={
                    <Button testTag="again" onPress={() => void read()}>
                      Try again
                    </Button>
                  }
                />
              </Show>
            }
          >
            <EmptyState
              testTag="nothing"
              icon="check"
              title="Nothing unread"
              description="Nothing new in your conversations."
            />
          </Show>
        }
      />
    </Page>
  )
}
