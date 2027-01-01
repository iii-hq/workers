/** The messages of a conversation or a thread. */
import {
  Avatar,
  Badge,
  type Bound,
  Box,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  IconButton,
  Image,
  iii,
  itemHandler,
  List,
  ListRow,
  Markdown,
  Row,
  Sheet,
  Show,
  Spacer,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { QUICK } from '../../../ui/src/emoji'
import type { Conversation, Reaction as Given, Message } from '../api'
import { act, call, silent } from '../api'
import { askDays, dayOf, past } from '../days'
import { EmojiSheet } from '../emoji-sheet'
import { askLinks, openLink, openTo } from '../links'
import { type Entry, menuOf, type OnMessage, takesReactions, wordsOf } from '../message-actions'
import { named, showPerson } from '../names'
import { cardWidth, LEAD } from '../parts'
import { ofMessage, useRemind } from '../remind'
import {
  type Attached,
  isPicture,
  type Card as LinkCard,
  type Row as MessageRow,
  type Passed,
  pagesOf,
  type Reaction,
  rows,
  withEnd,
} from '../rows'
import { me, people } from '../state'
import type { Talk } from '../talk'
import { emoji } from '../writing'
import { openFile, pickFile } from './files'

/** As many as stand beside each other on a small phone, with the button for the others. */
const FEW = QUICK.slice(0, 5)

/** Where the words of a message begin: under the name, beside the picture of who wrote it. */
const GAP = 10
const INDENT = LEAD + GAP

/** Rows in a Sheet: it brings its own sides. */
const FLUSH: [number, number] = [0, 1]

export function Messages(props: {
  talk: Talk
  thread: boolean
  conversation: Conversation | undefined
  writable: boolean
  /** The room at each side. */
  side: number
  /** What stands over the field below. */
  under: string
  onEdit: (m: Message) => void
}) {
  const list = createList<MessageRow>({ key: 'key', kind: 'kind' })
  /** It begins at a message and goes on after it. The list is made anew when that changes. */
  const goesOn = props.talk.part() === 'after'
  const title = () =>
    !props.conversation || props.conversation.kind === 'direct' ? 'the conversation' : `#${props.conversation.title}`
  createEffect(() => {
    const messages = props.talk.messages()
    if (iii.env.visible) void askDays(messages.map((m) => m.at))
    askLinks(messages.flatMap((m) => [m.text, m.forward?.text ?? '']))
  })
  /** The messages whose long code is shown to the end. */
  const [whole, setWhole] = createSignal<ReadonlySet<string>>(new Set())
  const unfold = (row: MessageRow) => setWhole((now) => new Set(now).add(row.key))
  /** A thread of today needs no line that says so. */
  const dated = () => !props.thread || props.talk.messages().some((m) => past(m.at))
  const all = createMemo(() =>
    rows(props.talk.messages(), props.talk.newAfter(), {
      inside: props.thread,
      title: title(),
      me: me()?.name,
      day: dated() ? dayOf : () => undefined,
      status: (name) => people().find((p) => p.name === name)?.status?.emoji ?? '',
      writable: props.writable,
      whole: (id) => whole().has(id),
      team: emoji(),
      people: people(),
      found: props.talk.found(),
    }),
  )
  createEffect(() => list.set(withEnd(all(), props.under)))
  const find = (row: MessageRow) => props.talk.messages().find((m) => m.id === row.key)
  /** Who wrote it, also when a program did it for them. */
  const author = (row: MessageRow) => {
    const m = find(row)
    if (m) showPerson(m.person.name)
  }

  /** The files beside the picture that is drawn, in the places of the row. */
  const attached = (row: MessageRow, at: number) => {
    const m = find(row)
    const rest = m?.files.filter((f) => f !== m.files.find(isPicture))
    if (m && rest?.[at]) void openFile(m, rest[at])
  }
  const picture = (row: MessageRow) => {
    const m = find(row)
    const f = m?.files.find(isPicture)
    if (m && f) void openFile(m, f)
  }
  const files = (row: MessageRow) => {
    const m = find(row)
    if (m) void pickFile(m)
  }
  /** The message the person is choosing a reaction for. */
  const [reacting, setReacting] = createSignal<Message | null>(null)
  const mine = (m: Message | null, emoji: string) => !!m?.reactions.some((r) => r.emoji === emoji && r.mine)
  const react = (m: Message | null | undefined, emoji: string | undefined) => {
    setReacting(null)
    if (m && emoji && props.writable)
      void act(() => call('message::react', { message: m.id, emoji, on: !mine(m, emoji) }))
  }
  const thread = (row: MessageRow) => {
    const m = find(row)
    // An answer that stands here, too, is of the thread it was written in.
    if (m && !props.thread) void iii.nav.push('thread', { conversation: m.conversation, message: m.thread ?? m.id })
  }
  const retry = (row: MessageRow) => {
    const m = find(row)
    if (m?.error) void act(() => call('message::retry', { id: m.outbox_id }))
  }
  /** The thread that an answer beside it is from. */
  const from = (row: MessageRow) => {
    const m = find(row)
    if (m?.thread) void iii.nav.push('thread', { conversation: m.conversation, message: m.thread, at: m.id })
  }
  const page = (row: MessageRow, at: number) => {
    const m = find(row)
    const p = m && pagesOf(m)[at]
    if (p) void iii.openUrl(p.url)
  }
  const drop = (row: MessageRow, at: number) => {
    const m = find(row)
    const gone = m && pagesOf(m)[at]?.url
    const stay = m?.previews.map((p) => p.url).filter((url) => url !== gone)
    if (gone) void act(() => call('message::edit', { message: m.id, previews: stay }))
  }
  const original = (row: MessageRow) => {
    const f = find(row)?.forward
    if (f?.can_open && !f.deleted) void openTo({ message: f.message })
  }
  /** The reaction whose people are shown. */
  const [given, setGiven] = createSignal<Given | null>(null)
  /** The message whose menu is open. */
  const [chosen, setChosen] = createSignal<OnMessage | null>(null)
  const menu = (row: MessageRow) => {
    const m = find(row)
    if (!m || m.happened || m.deleted) return
    setChosen({
      message: m,
      writable: props.writable,
      thread: props.thread,
      reply: () => thread(row),
      edit: () => props.onEdit(m),
      remind: () => remind(ofMessage(m), `${m.person.display_name}: ${named(wordsOf(m)) || (m.files[0]?.name ?? '')}`),
    })
  }
  /** What stands in the menu is read once: a message that changes meanwhile moves nothing under the finger. */
  const entries = createMemo(() => {
    const on = chosen()
    return on ? menuOf(on) : []
  })
  const toReact = () => {
    const on = chosen()
    return on && takesReactions(on) ? on.message : null
  }
  let choosing = false
  const choose = async (entry: Entry) => {
    if (choosing) return
    choosing = true
    // A question comes over the Sheet: it is not closed to ask.
    if (entry.asks) await entry.run()
    setChosen(null)
    if (!entry.asks) await entry.run()
    choosing = false
  }
  const { remind, sheet } = useRemind()

  const File = (p: { of: Bound<Attached>; at: number }) => (
    <Card
      visible={p.of.on}
      width={cardWidth()}
      padding={[8, 12]}
      onPress={(row: MessageRow) => attached(row, p.at)}
      onLongPress={menu}
    >
      <Row gap={10} align="center">
        <Icon name={p.of.icon} size={18} tone="muted" />
        <Column gap={0} weight={1}>
          <Text role="smallStrong" maxLines={1} overflow="middle" text={p.of.name} />
          <Text role="small" tone="faint" text={p.of.size} />
        </Column>
      </Row>
    </Card>
  )
  const Said = (p: { of: Bound<Reaction>; at: number }) => (
    <Chip
      testTag={`reaction-${p.at}`}
      visible={p.of.on}
      selected={p.of.mine}
      text={p.of.text}
      onPress={(row: MessageRow) => {
        const m = find(row)
        react(m, m?.reactions[p.at]?.emoji)
      }}
      onLongPress={(row: MessageRow) => setGiven(find(row)?.reactions[p.at] ?? null)}
    />
  )
  /** What the sender's machine read behind a link. */
  const Page = (p: { of: Bound<LinkCard>; at: number }) => (
    <Card
      testTag={`page-${p.at}`}
      visible={p.of.on}
      width={cardWidth()}
      padding={[10, 12]}
      onPress={(row: MessageRow) => page(row, p.at)}
      onLongPress={menu}
    >
      <Row gap={12} align="start">
        <Column gap={2} weight={1}>
          <Text role="small" tone="faint" maxLines={1} text={p.of.site} />
          <Text role="strong" maxLines={1} text={p.of.title} />
          <Text role="small" tone="muted" maxLines={2} text={p.of.text} />
        </Column>
        <Image
          visible={p.of.hasPicture}
          file={p.of.picture}
          width={56}
          height={56}
          radius={6}
          fit="cover"
          a11yLabel="Picture of the page"
        />
        <IconButton
          testTag={`drop-${p.at}`}
          visible={p.of.mine}
          icon="x"
          label="Remove this preview"
          size={28}
          tone="faint"
          onPress={(row: MessageRow) => drop(row, p.at)}
        />
      </Row>
    </Card>
  )
  /** What was passed on, as it was said there. */
  const PassedOn = (p: { of: Bound<Passed> }) => (
    <Card
      testTag="passed"
      visible={p.of.on}
      width={cardWidth()}
      gap={6}
      padding={[10, 12]}
      onPress={original}
      onLongPress={menu}
    >
      <Row gap={8} align="center">
        <Avatar name={p.of.name} size={20} />
        <Text role="smallStrong" maxLines={1} text={p.of.name} />
        <Text role="small" tone="faint" weight={1} maxLines={1} text={p.of.from} />
        <Timestamp at={p.of.at} style="dateTime" role="small" tone="faint" />
      </Row>
      <Markdown
        visible={p.of.hasText}
        dense
        text={p.of.text}
        images={p.of.images}
        onLink={itemHandler((_: MessageRow, href: string) => openLink(href))}
      />
    </Card>
  )
  /** The reactions, who answered, and how it stands with the message. */
  const Under = (p: { row: Bound<MessageRow> }) => (
    <>
      <Row visible={p.row.hasReactions} wrap gap={6}>
        <Said of={p.row.reaction0} at={0} />
        <Said of={p.row.reaction1} at={1} />
        <Said of={p.row.reaction2} at={2} />
        <Said of={p.row.reaction3} at={3} />
        <Said of={p.row.reaction4} at={4} />
        <Said of={p.row.reaction5} at={5} />
      </Row>
      <Row visible={p.row.hasReplies} gap={4} align="center">
        <Avatar name={p.row.replier0} size={20} />
        <Avatar visible={p.row.hasReplier1} name={p.row.replier1} size={20} />
        <Button small kind="ghost" text={p.row.replies} onPress={thread} />
        <Badge visible={p.row.hasFresh} variant="accent" text={p.row.fresh} />
      </Row>
      <Row visible={p.row.hasNote} gap={6} align="center">
        <Icon name={p.row.noteIcon} size={12} tone={p.row.noteTone} />
        <Text role="small" tone={p.row.noteTone} weight={1} text={p.row.note} />
        <Button visible={p.row.failed} small text="Send again" onPress={retry} />
      </Row>
    </>
  )
  const Body = (p: { row: Bound<MessageRow> }) => (
    <Column gap={6}>
      <Markdown
        testTag="words"
        visible={p.row.hasText}
        selectable
        text={p.row.text}
        images={p.row.images}
        onLink={itemHandler((_: MessageRow, href: string) => openLink(href))}
      />
      <PassedOn of={p.row.passed} />
      <Button testTag="unfold" visible={p.row.hasFold} small kind="ghost" text={p.row.fold} onPress={unfold} />
      <Image
        testTag="photo"
        visible={p.row.hasPicture}
        file={p.row.picture}
        aspect={p.row.aspect}
        width={p.row.width}
        radius={8}
        a11yLabel="Picture"
        onPress={itemHandler((row: MessageRow) => picture(row))}
      />
      <File of={p.row.file0} at={0} />
      <File of={p.row.file1} at={1} />
      <File of={p.row.file2} at={2} />
      <Button visible={p.row.hasMoreFiles} small kind="ghost" icon="paperclip" text={p.row.moreFiles} onPress={files} />
      <Page of={p.row.card0} at={0} />
      <Page of={p.row.card1} at={1} />
      <Page of={p.row.card2} at={2} />
      <Under row={p.row} />
    </Column>
  )
  const More = () => (
    <IconButton testTag="menu" icon="ellipsis" label="More about this message" size={28} tone="faint" onPress={menu} />
  )
  /** Over a message: that it is pinned, or that it stands in a thread and in the conversation. */
  const Over = (p: { row: Bound<MessageRow> }) => (
    <>
      <Row visible={p.row.hasPinned} gap={6} padding={[0, 0, 2, INDENT]} align="center">
        <Icon name="pin" size={12} tone="faint" />
        <Text role="small" tone="muted" weight={1} maxLines={1} text={p.row.pinned} />
      </Row>
      <Row visible={p.row.hasAlso} gap={6} padding={[0, 0, 2, INDENT]} align="center">
        <Icon name="message-square" size={12} tone="faint" />
        <Text
          testTag="also"
          role="small"
          tone="muted"
          weight={1}
          maxLines={1}
          text={p.row.also}
          onPress={props.thread ? undefined : from}
        />
      </Row>
    </>
  )
  const Marks = (p: { row: Bound<MessageRow> }) => (
    <>
      <Icon visible={p.row.saved} name="flag" size={14} tone="muted" />
      <Row visible={p.row.hasRemind} gap={4} align="center">
        <Icon name="timer" size={14} tone="muted" />
        <Timestamp at={p.row.remind} style={p.row.remindStyle} role="small" tone="faint" />
      </Row>
    </>
  )

  return (
    <Show
      when={!props.talk.error()}
      fallback={
        <EmptyState
          icon="circle-alert"
          title={silent() ?? 'These messages could not be read'}
          description={silent() ? 'What was said is here again when the chat runs.' : (props.talk.error() ?? '')}
          actions={<Button onPress={() => void props.talk.load()}>Try again</Button>}
        />
      }
    >
      <List
        testTag={props.thread ? 'replies' : 'messages'}
        weight={1}
        anchor={goesOn ? null : 'bottom'}
        contentPadding={[8, props.side]}
        source={list}
        onStartReached={() => void props.talk.older()}
        onEndReached={props.talk.ended}
        header={
          <Show when={goesOn && props.talk.hasEarlier()}>
            <Row padding={[4, 0]}>
              <Button
                testTag="earlier"
                small
                icon="arrow-up"
                onPress={() => void props.talk.show(props.talk.found(), 'before')}
              >
                Earlier messages
              </Button>
            </Row>
          </Show>
        }
        templates={[
          (row) => (
            <Column padding={[12, 0, 2, 0]}>
              <Over row={row} />
              <Row gap={GAP} align="start">
                <Avatar testTag="face" visible={row.isPerson} name={row.name} size={LEAD} onPress={author} />
                <Box visible={row.isApp} width={LEAD} height={LEAD} contentAlign="center">
                  <Text size={24} text={row.app} />
                </Box>
                <Column gap={2} weight={1}>
                  <Row gap={8} align="center">
                    <Text
                      testTag="author"
                      role="strong"
                      text={row.name}
                      maxLines={1}
                      onPress={author}
                      onLongPress={menu}
                    />
                    <Text visible={row.hasStatus} text={row.status} />
                    <Badge visible={row.agent} icon="bot" text="agent" />
                    <Badge visible={row.isApp} text="app" />
                    <Text visible={row.isApp} role="small" tone="faint" maxLines={1} text={row.forWho} />
                    <Timestamp at={row.at} style="time" role="small" tone="faint" />
                    <Marks row={row} />
                    <Spacer weight={1} />
                    <More />
                  </Row>
                  <Body row={row} />
                </Column>
              </Row>
            </Column>
          ),
          (row) => (
            <Row gap={GAP} padding={[0, 0, 0, INDENT]} align="start">
              <Column weight={1} padding={[4, 0]}>
                <Body row={row} />
              </Column>
              <More />
            </Row>
          ),
          (row) => (
            <Column gap={4} padding={[10, 0, 4, 0]}>
              <Over row={row} />
              <Row gap={8} padding={[0, 0, 0, INDENT]} align="center">
                <Text visible={row.isEvent} role="small" tone="muted" text={row.name} />
                <Markdown visible={row.me} weight={1} text={row.text} images={row.images} />
                <Timestamp at={row.at} style="time" role="small" tone="faint" />
                <Marks row={row} />
                <IconButton
                  testTag="menu"
                  visible={row.hasMenu}
                  icon="ellipsis"
                  label="More about this message"
                  size={28}
                  tone="faint"
                  onPress={menu}
                />
              </Row>
              <Column gap={6} padding={[0, 0, 0, INDENT]}>
                <Under row={row} />
              </Column>
            </Column>
          ),
          (row) => (
            <Column>
              <Spacer size={1} />
              <Row visible={row.hasLine} padding={[14, 0, 2, 0]} justify="center">
                <Text role="smallStrong" tone={row.lineTone} text={row.line} />
              </Row>
            </Column>
          ),
        ]}
        empty={
          <Show when={!props.talk.loading()} fallback={<Spinner padding={32} />}>
            <EmptyState
              icon="message-circle"
              title="Nothing here yet"
              description={props.writable ? 'Write the first message below.' : null}
            />
          </Show>
        }
      />
      <EmojiSheet
        testTag="reactions"
        each="react"
        title="React"
        open={reacting() !== null}
        isOn={(one) => mine(reacting(), one)}
        onPick={(one) => react(reacting(), one)}
        onDismiss={() => setReacting(null)}
      />
      <Sheet testTag="menu-sheet" open={chosen() !== null} title="Message" onDismiss={() => setChosen(null)}>
        <Column>
          <Show when={toReact()}>
            {(m) => (
              <Row gap={6} padding={[0, 0, 8, 0]} align="center">
                <For each={FEW}>
                  {(emoji) => (
                    <Chip
                      testTag={`quick-${emoji}`}
                      text={emoji}
                      selected={mine(m(), emoji)}
                      onPress={() => {
                        react(m(), emoji)
                        setChosen(null)
                      }}
                    />
                  )}
                </For>
                <Spacer weight={1} />
                <IconButton
                  testTag="more-reactions"
                  icon="heart"
                  label="More reactions"
                  size={40}
                  onPress={() => {
                    setReacting(m())
                    setChosen(null)
                  }}
                />
              </Row>
            )}
          </Show>
          <For each={entries()}>
            {(group, at) => (
              <>
                <Divider visible={at() > 0} />
                <For each={group}>
                  {(entry) => (
                    <ListRow
                      testTag={`menu-${entry.id}`}
                      padding={FLUSH}
                      icon={entry.icon}
                      title={entry.label}
                      tone={entry.destructive ? 'danger' : 'default'}
                      onPress={() => void choose(entry)}
                    />
                  )}
                </For>
              </>
            )}
          </For>
        </Column>
      </Sheet>
      <Sheet testTag="given" open={given() !== null} title={given()?.emoji ?? ''} onDismiss={() => setGiven(null)}>
        <Column>
          <For each={given()?.people ?? []}>
            {(p) => (
              <ListRow
                testTag="giver"
                padding={FLUSH}
                title={p.name === me()?.name ? 'You' : p.display_name}
                leading={<Avatar name={p.display_name} size={28} />}
              />
            )}
          </For>
        </Column>
      </Sheet>
      {sheet()}
    </Show>
  )
}
