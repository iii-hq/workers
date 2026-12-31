import {
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation } from '../api'
import { act, call } from '../api'
import { canAdd, useBookmarks } from '../bookmarks'
import { type OnConversation, rowsOf } from '../conversation-actions'
import { Notifications, nameOf, useConversationMenu } from '../conversation-menu'
import { Tabs } from '../lines'
import { Section } from '../parts'
import { conversation, online, outside, readLists, status } from '../state'
import { Members } from './new'
import { Pins } from './pins'
import { SentFiles } from './sent-files'

type Tab = 'about' | 'people' | 'pins' | 'files'

/** What a conversation is, who is in it, and what everyone here finds again. */
export function DetailsPage(props: { params: JsonObject }) {
  const page = usePage()
  const id = String(props.params.conversation)
  const c = createMemo(() => conversation(id))
  const tabs = createMemo<{ id: Tab; label: string; count?: number }[]>(() => [
    { id: 'about', label: 'About' },
    { id: 'people', label: 'People' },
    ...(status()?.can.pins || c()?.pins ? [{ id: 'pins' as const, label: 'Pins', count: c()?.pins }] : []),
    { id: 'files', label: 'Files' },
  ])
  const [tab, setTab] = createSignal(String(props.params.tab ?? 'about'))
  const at = () =>
    Math.max(
      0,
      tabs().findIndex((t) => t.id === tab()),
    )
  const is = (one: Tab) => tabs()[at()].id === one
  const { on, sheets } = useConversationMenu({ left: () => page.pop() })
  const bookmarks = useBookmarks(c)
  return (
    <Page
      testTag="details"
      title="Details"
      subtitle={c() ? nameOf(c() as Conversation) : null}
      top={<Tabs of={tabs()} at={at()} onSelect={(index) => setTab(tabs()[index].id)} />}
    >
      <Show when={c()} keyed={false} fallback={<EmptyState icon="hash" title="This conversation is not here" />}>
        {(now) => (
          <>
            <Show when={is('about')}>
              <About on={on(now())} onBookmark={bookmarks.add} />
            </Show>
            <Show when={is('people')}>
              <Members conversation={id} />
            </Show>
            <Show when={is('pins')}>
              <Pins conversation={id} />
            </Show>
            <Show when={is('files')}>
              <SentFiles conversation={id} />
            </Show>
          </>
        )}
      </Show>
      {sheets()}
      {bookmarks.sheet()}
    </Page>
  )
}

const PRIVATE = "Private: only the people in it can see it. The team's server cannot read it."
const OPEN =
  "Open: everyone on the team can find, read and join it, and whoever runs the team's server could read it, too."
const DIRECT =
  'Encrypted on your machines. The server keeps what it cannot read, and knows who writes to whom and when.'

function About(props: { on: OnConversation; onBookmark: () => void }) {
  const c = () => props.on.conversation
  const canChange = () => c().member && !c().archived && !c().main && online() && !outside()
  const change = async () => {
    const words = await iii.ui.prompt({
      title: `What #${c().title} is for`,
      initial: c().topic,
      confirm: 'Save',
    })
    if (words === null || words.trim() === c().topic) return
    await act(async () => {
      await call('conversation::update', { conversation: c().id, topic: words.trim() })
      await readLists()
    })
  }
  return (
    <Scroll weight={1}>
      <Column padding={[4, 0, 16, 0]}>
        <Show when={c().kind !== 'direct'}>
          <Row gap={8} padding={[8, 10, 8, 16]} align="center">
            <Column gap={2} weight={1}>
              <Text role="small" tone="muted">
                Topic
              </Text>
              <Text testTag="topic-now" text={c().topic || 'Nobody has said what this channel is for yet.'} />
            </Column>
            <IconButton
              testTag="change-topic"
              icon="pencil"
              label="Change the topic"
              visible={canChange()}
              onPress={() => void change()}
            />
          </Row>
          <Row visible={!c().main} wrap gap={4} padding={[4, 16, 0, 16]}>
            <Text role="small" tone="muted" text={`Created by ${c().created_by.display_name} on`} />
            <Timestamp at={c().created_at} style="date" role="small" tone="muted" />
          </Row>
        </Show>
        <Text
          testTag="who-reads"
          role="small"
          tone="muted"
          padding={[4, 16]}
          text={c().kind === 'direct' ? DIRECT : c().kind === 'private' ? PRIVATE : OPEN}
        />
        <Show when={c().member && !outside()}>
          <Section>Notifications</Section>
          <Notifications conversation={c()} />
        </Show>
        <Show when={canAdd(c()) || rowsOf(props.on).length > 0}>
          <Section>{c().kind === 'direct' ? 'Conversation' : 'Channel'}</Section>
          <ListRow
            testTag="new-bookmark"
            padding={[0, 16]}
            icon="link"
            title="Add a bookmark"
            visible={canAdd(c())}
            onPress={props.onBookmark}
          />
          <For each={rowsOf(props.on)}>
            {(a) => (
              <ListRow
                testTag={`do-${a.id}`}
                padding={[0, 16]}
                icon={a.icon(c())}
                title={a.row?.(c()) ?? ''}
                tone={a.destructive ? 'danger' : 'default'}
                enabled={!a.online || online()}
                onPress={() => void act(async () => a.run(props.on), `${a.id} ${c().id}`)}
              />
            )}
          </For>
        </Show>
      </Column>
    </Scroll>
  )
}
