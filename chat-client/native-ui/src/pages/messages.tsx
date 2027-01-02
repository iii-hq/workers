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
  type JSX,
  List,
  ListRow,
  Markdown,
  onCleanup,
  Row,
  Sheet,
  Show,
  Spacer,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { QUICK } from '../../../ui/src/emoji'
import type { Conversation, Reaction as Given, Message } from '../api'
import { act, call, silent } from '../api'
import { Question, ThingCard, VoiceLine } from '../carried'
import { askDays, dayOf, past } from '../days'
import { draws13, newIcon } from '../drawn'
import { EmojiSheet } from '../emoji-sheet'
import { useHand } from '../hand'
import { askLinks, openLink, openTo } from '../links'
import { type Entry, hasAgents, menuOf, type OnMessage, takesReactions, wordsOf } from '../message-actions'
import { named, PERSON, showPerson } from '../names'
import { Bot, CARD, edge, Face, FILE, isComputer, isOpened, isWide, Loading, NotRead, Tile } from '../parts'
import { answerTo } from '../question'
import { ofMessage, useRemind } from '../remind'
import {
  type Attached,
  filesOf,
  type Card as LinkCard,
  type Row as MessageRow,
  menuRoom,
  type Passed,
  pagesOf,
  type Reaction,
  rows,
  type Shown,
  withEnd,
} from '../rows'
import { me, people } from '../state'
import type { Talk } from '../talk'
import { openThing } from '../things'
import { Player } from '../voice'
import { emoji } from '../writing'
import { openFile, pickFile } from './files'

/** As many as stand beside each other on a small phone, with the button for the others. */
const FEW = QUICK.slice(0, 5)

/** Those under a pointer: with what else is done there they stand over the words. */
const THREE = QUICK.slice(0, 3)
/** So far the ground of a message goes past its words. */
const GROUND = 12
/** How large a button under a pointer is. */
const TOOL = 34

/** Rows in a Sheet: it brings its own sides. */
const FLUSH: [number, number] = [0, 1]

export function Messages(props: {
  talk: Talk
  thread: boolean
  conversation: Conversation | undefined
  writable: boolean
  /** The room at each side. */
  side: number
  /** How wide the column is, with that. */
  column: number
  /** It stands in a column beside the conversation. */
  narrow?: boolean
  /** Opens a thread. Without it, on a page of its own. */
  onThread?: (message: string, at?: string) => void
  /** What stands over the field below. */
  under: string
  onEdit: (m: Message) => void
}) {
  const list = createList<MessageRow>({ key: 'key', kind: 'kind' })
  const face = () => (props.narrow ? 28 : isWide() ? 36 : 32)
  /** Where the words of a message begin: under the name, beside the picture of who wrote it. */
  const gap = () => (isWide() && !props.narrow ? 12 : 10)
  const indent = () => face() + gap()
  /** Over a message and under it. */
  const over = () => (isWide() ? 9 : 8)
  const below = () => over() - 2
  /** How wide the words of a message may be. */
  const room = () => props.column - 2 * props.side - indent()
  /** A card is no wider than it is worth. Where there is no more room than that, as on a phone, it takes the line. */
  const width = (most: number) => {
    const free = room() - menuRoom()
    return free > most ? most : isWide() && !props.narrow ? free : null
  }
  /** An open foldable is a phone to the app, and has the room of a small window. */
  const hasLine = () => isWide() || room() > CARD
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
      face: face(),
      // The face, the time and the menu take some 190, and a letter 7.
      letters: (props.column - 190) / 7,
      room: room(),
      found: props.talk.found(),
    }),
  )
  /**
   * As a phone bends the list has less room, and stays at its end only where its last row is another one: once as its
   * lines get shorter, and once as it has become lower.
   */
  const bent = createMemo(() => (isOpened() ? `${props.column} ${edge()?.at}` : ''))
  const [settled, setSettled] = createSignal('')
  createEffect(() => {
    const now = bent()
    const wait = setTimeout(() => setSettled(now), 300)
    onCleanup(() => clearTimeout(wait))
  })
  createEffect(() => list.set(withEnd(all(), props.under + bent() + settled())))
  const find = (row: MessageRow) => props.talk.messages().find((m) => m.id === row.key)
  /** Who wrote it, also when a program did it for them. */
  const author = (row: MessageRow) => {
    const m = find(row)
    if (m) showPerson(m.person.name)
  }

  /** The files beside the picture that is drawn, in the places of the row. */
  const attached = (row: MessageRow, at: number) => {
    const m = find(row)
    const f = m && filesOf(m).others[at]
    if (m && f) void openFile(m, f)
  }
  const picture = (row: MessageRow) => {
    const m = find(row)
    const f = m && filesOf(m).picture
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
  const openThread = (m: Message, message: string, at?: string) => {
    if (props.onThread) props.onThread(message, at)
    else void iii.nav.push('thread', { conversation: m.conversation, message, ...(at ? { at } : {}) })
  }
  const thread = (row: MessageRow) => {
    const m = find(row)
    // An answer that stands here, too, is of the thread it was written in.
    if (m && !props.thread) openThread(m, m.thread ?? m.id)
  }
  const retry = (row: MessageRow) => {
    const m = find(row)
    if (m?.error) void act(() => call('message::retry', { id: m.outbox_id }))
  }
  /** The thread that an answer beside it is from. */
  const from = (row: MessageRow) => {
    const m = find(row)
    if (m?.thread) openThread(m, m.thread, m.id)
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
  const answer = async (row: MessageRow, at: number) => {
    const m = find(row)
    if (m && props.writable) await answerTo(m, at)
  }
  /** The voice message that is listened to. */
  const [heard, setHeard] = createSignal<Message | null>(null)
  const play = (row: MessageRow) => setHeard(find(row) ?? null)
  /** The reaction whose people are shown. */
  const [given, setGiven] = createSignal<Given | null>(null)
  /** The message whose menu is open. */
  const [chosen, setChosen] = createSignal<OnMessage | null>(null)
  const menu = (row: MessageRow) => {
    const m = find(row)
    if (!m || m.happened || m.deleted) return
    const on: OnMessage = {
      message: m,
      writable: props.writable,
      thread: props.thread,
      reply: () => thread(row),
      edit: () => props.onEdit(m),
      agent: () => hand.agent(m),
      ticket: () => hand.ticket(m, props.writable ? (props.thread ? (m.thread ?? m.id) : m.conversation) : null),
      remind: () => remind(ofMessage(m), `${m.person.display_name}: ${named(wordsOf(m)) || (m.files[0]?.name ?? '')}`),
    }
    // With a mouse the menu opens at the message; on a phone it comes from below.
    if (isComputer()) void showMenu(on)
    else setChosen(on)
  }
  const showMenu = async (on: OnMessage) => {
    const react = {
      label: 'React…',
      icon: newIcon('smile', 'heart'),
      run: () => setReacting(on.message),
      destructive: false,
      divider: false,
    }
    const all = [
      ...(takesReactions(on) ? [react] : []),
      ...menuOf(on).flatMap((group, at) => group.map((entry, i) => ({ ...entry, divider: at > 0 && i === 0 }))),
    ]
    const which = await iii.ui.actionMenu(null, {
      actions: all.map(({ label, icon, destructive, divider }) => ({ label, icon, destructive, divider })),
    })
    await all[which]?.run()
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
  const hand = useHand()

  const Thing = (p: { of: Bound<Shown>; at: number }) => (
    <ThingCard
      of={p.of}
      at={p.at}
      width={width(CARD)}
      onPress={(row) => openThing(find(row)?.things[p.at])}
      onLongPress={menu}
    />
  )
  const File = (p: { of: Bound<Attached>; at: number }) => (
    <Card
      testTag={`file-${p.at}`}
      visible={p.of.on}
      width={width(FILE)}
      padding={[8, 14, 8, 8]}
      onPress={(row: MessageRow) => attached(row, p.at)}
      onLongPress={menu}
    >
      <Row gap={12} align="center">
        <Tile icon={p.of.icon} size={44} />
        <Column gap={0} weight={1}>
          <Text role="strong" maxLines={1} overflow="middle" text={p.of.name} />
          <Text role="small" tone="muted" text={p.of.size} />
        </Column>
        <Icon name="download" size={16} tone="muted" />
      </Row>
    </Card>
  )
  const Said = (p: { of: Bound<Reaction>; at: number }) => (
    <Chip
      testTag={`reaction-${p.at}`}
      visible={p.of.on}
      selected={p.of.mine}
      hue={p.of.hue}
      text={p.of.text}
      count={p.of.count}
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
      width={width(CARD)}
      flush
      padding={draws13() ? null : p.of.room}
      onPress={(row: MessageRow) => page(row, p.at)}
      onLongPress={menu}
    >
      <Row gap={draws13() ? 14 : 12} align="center" padding={draws13() ? p.of.room : 0}>
        <Image
          visible={p.of.hasPicture}
          file={p.of.picture}
          width={draws13() ? 92 : 84}
          height={draws13() ? 92 : 72}
          radius={draws13() ? 0 : 8}
          fit="cover"
          a11yLabel="Picture of the page"
        />
        <Column gap={2} weight={1}>
          <Text role="strong" fontWeight="semibold" maxLines={1} text={p.of.title} />
          <Text role="small" tone="muted" maxLines={2} text={p.of.text} />
          <Text visible={p.of.hasSite} role="small" tone="faint" maxLines={1} text={p.of.site} />
        </Column>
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
      kind={draws13() ? 'quiet' : 'card'}
      selected={!draws13()}
      gap={6}
      padding={[7, 11]}
      alignSelf={hasLine() ? 'start' : 'stretch'}
      onPress={original}
      onLongPress={menu}
    >
      <Row gap={8} align="center">
        <Text role="smallStrong" fontWeight="semibold" maxLines={1} text={p.of.by} />
        <Text
          visible={p.of.isBrief}
          role="small"
          tone="muted"
          weight={hasLine() ? 0 : 1}
          maxLines={1}
          text={p.of.brief}
        />
        <Timestamp visible={p.of.isLong} at={p.of.at} style="dateTime" role="codeSmall" tone="faint" />
      </Row>
      <Column visible={p.of.isLong}>
        <Markdown
          visible={p.of.hasText}
          dense
          names={PERSON}
          text={p.of.text}
          images={p.of.images}
          onLink={itemHandler((_: MessageRow, href: string) => openLink(href))}
        />
      </Column>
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
      <Row visible={p.row.hasReplies} gap={8} align="center" padding={[2, 0]}>
        <Image src={p.row.repliers} width={p.row.repliersWidth} height={20} a11yLabel="Who answered" />
        <Text
          testTag="answers"
          role="strong"
          fontWeight="semibold"
          padding={[4, 0]}
          text={p.row.replies}
          onPress={thread}
        />
        <Badge visible={p.row.hasFresh} hue="teal" text={p.row.fresh} />
        <Row gap={4}>
          <Text role="small" tone="muted" text="Last one" />
          <Timestamp at={p.row.lastReply} style={p.row.lastStyle} role="small" tone="muted" />
        </Row>
      </Row>
      <Row visible={p.row.hasNote} gap={6} align="center">
        <Icon visible={p.row.hasNoteIcon} name={p.row.noteIcon} size={12} tone={p.row.noteTone} />
        <Text role="small" tone={p.row.noteTone} weight={1} text={p.row.note} />
        <Button visible={p.row.failed} small text="Send again" onPress={retry} />
      </Row>
    </>
  )
  const Body = (p: { row: Bound<MessageRow> }) => (
    <Column gap={6}>
      <PassedOn of={p.row.passed} />
      <Markdown
        testTag="words"
        visible={p.row.hasText}
        selectable
        size={15}
        names={PERSON}
        text={p.row.text}
        images={p.row.images}
        onLink={itemHandler((_: MessageRow, href: string) => openLink(href))}
      />
      <Button testTag="unfold" visible={p.row.hasFold} small kind="ghost" text={p.row.fold} onPress={unfold} />
      <Image
        testTag="photo"
        visible={p.row.hasPicture}
        file={p.row.picture}
        aspect={p.row.aspect}
        width={p.row.width}
        radius={12}
        a11yLabel="Picture"
        onPress={itemHandler((row: MessageRow) => picture(row))}
      />
      <File of={p.row.file0} at={0} />
      <File of={p.row.file1} at={1} />
      <File of={p.row.file2} at={2} />
      <Button visible={p.row.hasMoreFiles} small kind="ghost" icon="paperclip" text={p.row.moreFiles} onPress={files} />
      <VoiceLine of={p.row.voice} width={width(CARD)} onPlay={play} onLongPress={menu} />
      <Question of={p.row.asked} onAnswer={(row, at) => void answer(row, at)} onLongPress={menu} />
      <Thing of={p.row.thing0} at={0} />
      <Thing of={p.row.thing1} at={1} />
      <Thing of={p.row.thing2} at={2} />
      <Thing of={p.row.thing3} at={3} />
      <Thing of={p.row.thing4} at={4} />
      <Page of={p.row.card0} at={0} />
      <Page of={p.row.card1} at={1} />
      <Page of={p.row.card2} at={2} />
      <Under row={p.row} />
    </Column>
  )
  const More = (p: { row?: Bound<MessageRow> }) =>
    draws13() ? null : (
      <IconButton
        testTag="menu"
        visible={p.row?.hasMenu ?? true}
        icon="ellipsis"
        label="More about this message"
        size={24}
        tone="faint"
        onPress={menu}
      />
    )
  /** What a pointer finds at a message: three reactions, and what is done most. A finger holds it for the menu. */
  const Tools = (p: { row: Bound<MessageRow> }) => (
    <Card testTag="tools" visible={p.row.hasMenu} kind="raised">
      <Row height={40} padding={[0, 5]} align="center">
        <Row visible={props.writable ? p.row.isSent : false}>
          {THREE.map((emoji) => (
            <Text
              testTag={`react-${emoji}`}
              width={TOOL}
              padding={[7, 0]}
              size={16}
              align="center"
              text={emoji}
              a11yLabel={`React with ${emoji}`}
              onPress={(row: MessageRow) => react(find(row), emoji)}
            />
          ))}
        </Row>
        <IconButton
          testTag="tool-reply"
          visible={props.thread ? false : p.row.isSent}
          icon="reply"
          label="Reply in a thread"
          size={TOOL}
          onPress={thread}
        />
        <IconButton
          testTag="tool-agent"
          visible={hasAgents() ? p.row.isSent : false}
          icon="bot"
          label="Give it to an agent"
          size={TOOL}
          onPress={(row: MessageRow) => {
            const m = find(row)
            if (m) hand.agent(m)
          }}
        />
        <IconButton testTag="menu" icon="ellipsis" label="More about this message" size={TOOL} onPress={menu} />
      </Row>
    </Card>
  )
  /** A message, as it is held or pointed at. An older app knows neither: there each has a button for its menu. */
  const Held = (p: { row: Bound<MessageRow>; over: number; children: JSX.Element }) =>
    draws13() ? (
      <Card testTag="held-message" kind="plain" onLongPress={menu}>
        <Box width={-1} hover={<Tools row={p.row} />}>
          <Column width={-1} padding={[p.over, GROUND, below(), GROUND]}>
            {p.children}
          </Column>
        </Box>
      </Card>
    ) : (
      <Column padding={[p.over, 0, below(), 0]}>{p.children}</Column>
    )
  /** Over a message: that it stands in a thread and in the conversation. */
  const Over = (p: { row: Bound<MessageRow> }) => (
    <Row visible={p.row.hasAlso} gap={6} padding={[0, 0, 2, indent()]} align="center">
      <Icon name={newIcon('message-square-text', 'message-square')} size={12} tone="faint" />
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
  )
  /** What stands behind the name: whose it is, that it is pinned, when it was said, and what the person keeps of it. */
  const Marks = (p: { row: Bound<MessageRow> }) => (
    <>
      <Text testTag="tag" visible={p.row.hasTag} role="small" tone="muted" maxLines={1} text={p.row.tag} />
      <Timestamp at={p.row.at} style="time" role="codeSmall" tone="faint" />
      <Icon visible={p.row.saved} name="flag" size={14} tone="muted" />
      <Row visible={p.row.hasRemind} gap={4} align="center">
        <Icon name="timer" size={14} tone="muted" />
        <Timestamp at={p.row.remind} style={p.row.remindStyle} role="codeSmall" tone="faint" />
      </Row>
    </>
  )

  return (
    <Show
      when={!props.talk.error()}
      fallback={
        <NotRead
          title={silent() ?? 'These messages could not be read'}
          why={silent() ? 'What was said is here again when the chat runs.' : props.talk.error()}
          onAgain={() => void props.talk.load()}
        />
      }
    >
      <List
        testTag={props.thread ? 'replies' : 'messages'}
        weight={1}
        anchor={goesOn ? null : 'bottom'}
        contentPadding={[14, props.side - (draws13() ? GROUND : 0)]}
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
            <Held row={row} over={over()}>
              <Over row={row} />
              <Row gap={gap()} align="start">
                <Avatar
                  testTag="face"
                  visible={row.isPerson}
                  name={row.name}
                  image={row.face}
                  size={face()}
                  onPress={author}
                />
                <Box visible={row.isBot} width={face()} height={face()} contentAlign="center">
                  <Bot onPress={author} />
                </Box>
                <Column gap={2} weight={1}>
                  <Row gap={8} align="center">
                    <Row gap={4} align="center">
                      <Text
                        testTag="author"
                        role="strong"
                        fontWeight="semibold"
                        text={row.name}
                        maxLines={1}
                        onPress={author}
                        onLongPress={menu}
                      />
                      <Text visible={row.hasStatus} text={row.status} />
                    </Row>
                    <Marks row={row} />
                    <Spacer weight={1} />
                    <More />
                  </Row>
                  <Text visible={row.hasLongTag} role="small" tone="muted" text={row.tag} />
                  <Body row={row} />
                </Column>
              </Row>
            </Held>
          ),
          (row) => (
            <Held row={row} over={2}>
              <Row gap={gap()} padding={[0, 0, 0, indent()]} align="start">
                <Column weight={1}>
                  <Body row={row} />
                </Column>
                <More />
              </Row>
            </Held>
          ),
          (row) => (
            <Held row={row} over={over()}>
              <Over row={row} />
              <Row visible={row.isEvent} wrap gap={8} justify="center" align="center">
                <Text testTag="happened" role="small" tone="muted" align="center" text={row.name} />
                <Timestamp at={row.at} style="time" role="codeSmall" tone="faint" />
              </Row>
              <Row visible={row.me} gap={8} padding={[0, 0, 0, indent()]} align="center">
                <Markdown weight={1} size={15} names={PERSON} text={row.text} images={row.images} />
                <Marks row={row} />
                <More row={row} />
              </Row>
              <Column gap={6} padding={[4, 0, 0, indent()]}>
                <Under row={row} />
              </Column>
            </Held>
          ),
          (row) => (
            <Column>
              <Spacer size={1} />
              <Row visible={row.hasLine} padding={[10, 0, 8, 0]} justify="center">
                <Text role="smallStrong" tone={row.lineTone} text={row.line} />
              </Row>
            </Column>
          ),
        ]}
        empty={
          <Show when={!props.talk.loading()} fallback={<Loading />}>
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
      <Sheet testTag="menu-sheet" open={chosen() !== null} onDismiss={() => setChosen(null)}>
        <Column>
          <Show when={toReact()}>
            {(m) => (
              <Row gap={6} padding={[0, 0, 8, 0]}>
                <For each={FEW}>
                  {(emoji) => (
                    // A `Button` has more room at its sides than a narrow phone has for five.
                    <Card
                      testTag={`quick-${emoji}`}
                      weight={1}
                      height={48}
                      padding={[10, 0]}
                      selected
                      tone={mine(m(), emoji) ? 'accent' : 'default'}
                      a11yLabel={`${mine(m(), emoji) ? 'Take back' : 'React with'} ${emoji}`}
                      onPress={() => {
                        react(m(), emoji)
                        setChosen(null)
                      }}
                    >
                      <Text size={20} align="center" text={emoji} />
                    </Card>
                  )}
                </For>
                <IconButton
                  testTag="more-reactions"
                  icon={newIcon('smile', 'heart')}
                  label="More reactions"
                  size={48}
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
                leading={<Face of={p} size={28} />}
              />
            )}
          </For>
        </Column>
      </Sheet>
      <Player of={heard()} onDismiss={() => setHeard(null)} />
      {sheet()}
      {hand.sheets()}
    </Show>
  )
}
