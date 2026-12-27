/**
 * What asks for one's attention on either board: a ticket that was assigned,
 * a question, a mention, an answer. A tap opens its ticket, on the board it
 * is on, and counts as reading it.
 */

import {
  Button,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  Icon,
  iii,
  List,
  ListRow,
  onMount,
  Page,
  Show,
  Spinner,
  StatusDot,
  StatusPanel,
} from '@iii-dev/native-ui'
import type { Notice, NoticeKind, Which } from '../api'
import { ago } from '../format'
import { inbox, markRead, now, online, readable, readInbox, signed, switchBoard, toast } from '../state'

const DID: Record<NoticeKind, string> = {
  assigned: 'assigned this to you',
  question: 'asks you',
  mention: 'mentioned you',
  reply: 'replied to you',
  comment: 'commented',
}

const ICON: Record<NoticeKind, string> = {
  assigned: 'user',
  question: 'circle-question-mark',
  mention: 'at-sign',
  reply: 'corner-down-right',
  comment: 'message-circle',
}

interface NoticeRow {
  key: string
  ticket: string
  board: Which
  at: string
  read: boolean
  unread: boolean
  icon: string
  title: string
  subtitle: string
}

const noticeRow = (n: Notice): NoticeRow => ({
  key: n.id,
  ticket: n.key,
  board: n.board,
  at: n.at,
  read: n.read,
  unread: !n.read,
  icon: ICON[n.kind],
  title: `${signed(n.by, n.owner)} ${DID[n.kind]}`,
  subtitle: [`${n.key}  ${n.title}`, n.text, ago(n.at, now())].filter(Boolean).join(' · '),
})

export function InboxPage() {
  const rows = createList<NoticeRow>({ key: 'key' })
  const [loaded, setLoaded] = createSignal(false)
  onMount(() => void readInbox().finally(() => setLoaded(true)))
  createEffect(() => rows.set((inbox()?.notices ?? []).map(noticeRow)))

  const mark = (what: { ids: string[] } | { up_to: string }) =>
    void markRead(what).catch((err: unknown) => toast(`Couldn't mark it as read: ${readable(err)}`, 'error'))

  const open = (row: NoticeRow) => {
    if (!row.read) mark({ ids: [row.key] })
    switchBoard(row.board, row.ticket)
    iii.nav.popToRoot()
  }

  return (
    <Page
      testTag="inbox"
      title="Inbox"
      top={
        <Show when={inbox()?.team_error}>
          {(why: () => string) => (
            <StatusPanel
              testTag="inbox-team-error"
              variant="warn"
              headline="What waits for you on the team board is not here"
              detail={why()}
              padding={[8, 12]}
            />
          )}
        </Show>
      }
      bottom={
        <Show when={(inbox()?.unread ?? 0) > 0}>
          <Button
            testTag="read-all"
            padding={[8, 12]}
            enabled={online()}
            onPress={() => {
              const newest = inbox()?.notices[0]?.at
              if (newest) mark({ up_to: newest })
            }}
          >
            Mark all read
          </Button>
        </Show>
      }
    >
      <List
        testTag="inbox-list"
        weight={1}
        source={rows}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              onPress={open}
              leading={<Icon name={row.icon} size={18} tone="muted" />}
              trailing={<StatusDot tone="accent" visible={row.unread} />}
            />
          ),
        ]}
        empty={
          <Show when={loaded()} fallback={<Spinner padding={24} />}>
            <EmptyState
              testTag="inbox-empty"
              icon="inbox"
              title={inbox() ? 'Nothing waits for you' : "Couldn't read the inbox"}
              description={inbox() ? 'Tickets assigned to you, questions and mentions show up here.' : undefined}
            />
          </Show>
        }
      />
    </Page>
  )
}
