/** The field to write in, of a conversation and of a thread, and what stands over it. */
import {
  Box,
  Button,
  Card,
  Checkbox,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  IconButton,
  Index,
  iii,
  type NodeRef,
  onCleanup,
  Row,
  Scroll,
  Sheet,
  Show,
  Spacer,
  Text,
} from '@iii-dev/native-ui'
import { type Asking, ready as canAsk, choicesIn } from '../../../ui/src/ask'
import { beginsCommand, commandLine, readCommand, saidIn } from '../../../ui/src/commands'
import { asksBefore, type Choice, choicesFor, wordAt } from '../../../ui/src/complete'
import { withEmoji } from '../../../ui/src/emoji'
import type { Mark } from '../../../ui/src/format'
import { goesOut, NEEDS_A_MACHINE, waitsIn } from '../../../ui/src/later'
import { plain } from '../../../ui/src/plain'
import { Adding } from '../add'
import type { Command, Conversation, Message, Ran } from '../api'
import { act, call, say, silent } from '../api'
import { allThere, filesIn, takeFiles, takeOut } from '../attached'
import { leave } from '../conversation-actions'
import { askEmoji, known } from '../emoji'
import { EmojiSheet } from '../emoji-sheet'
import { AskCard, fileWidth, Going, GoingThing, HeldTray, MakeIt, Offer, Tray, UnderTray, Words } from '../field'
import { askLeft, discards } from '../half-done'
import { useHeld } from '../held'
import { closed, goesOn, isOn, lastWord, MARKS, withLink, withMark } from '../marks'
import { used } from '../own'
import { hasHeads } from '../parts'
import { Paused } from '../paused'
import { namesOf, withoutQuestion } from '../question'
import { quoted, setQuoted } from '../quote'
import { useRecorder } from '../recorder'
import { conversation, conversations, me, people, setOpen, status } from '../state'
import { addedIn, change as changeAdded, dropThing, readKinds, takeAdded } from '../things'
import { Speaking } from '../voice'
import { pickTime, place, WhenChips } from '../when'
import { commandsOf, drafts, emoji, scheduled, textIn, write } from '../writing'

/** The buttons under the words: five and the one that sends fit a small phone, each wide enough for a thumb. */
const TOOL = 42
/** What stands in a box of its own: what adds to a message, and what sends it. */
const BOX = 40

/** A message has up to so many letters; the worker refuses more. */
const MAX_TEXT = 12_000

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  /** The room at each side: the page's own. */
  side: number
  /** How wide the column is that it stands in. */
  column: number
  editing: Message | null
  /** What an edit goes on with that somebody left. */
  resumed?: string
  onEdited: () => void
  /** Opens the page again, when they went from an edit that they want to go on with. */
  onBack: () => void
  /** Told when something comes or goes over the field, or the field grows. */
  onUnder: (what: string) => void
  onSent: (message: string) => void
  /** Given what sends it, for the page's own keys, and again as it is written in: two may be on one page. */
  onReady: (send: () => void) => void
}) {
  const key = props.thread ?? props.conversation.id
  const at = () => ({ conversation: props.conversation.id, ...(props.thread ? { thread: props.thread } : {}) })
  const [edited, setEdited] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  /** In a thread: the answer goes to the conversation, too. Off again after each. */
  const [also, setAlso] = createSignal(false)
  /** What came of a command, or why it was not done: it stands there until something is written. */
  const [answer, setAnswer] = createSignal<{ words: string; wrong: boolean } | null>(null)
  const [formatting, setFormatting] = createSignal(false)
  const [sheet, setSheet] = createSignal<'emoji' | 'later' | 'add' | null>(null)
  const text = () => (props.editing ? edited() : textIn(key))
  /** How wide it is inside, without its edge and the room beside that. */
  const room = () => props.column - 2 * props.side - 22
  /** Five of them between the first button and the last, which the smallest phones have less room for. */
  const tool = () => Math.min(TOOL, Math.floor((room() - 2 * BOX) / 5))
  let told = 0
  drafts.place(key, props.conversation.id, props.thread)
  // Of what was passed on only the note is one's own.
  const ownWords = (m: Message) => (m.forward ? m.forward.note : m.said)
  let resumed = props.resumed
  createEffect((was: Message | null) => {
    const now = props.editing
    if (now && now !== was) setEdited(resumed ?? ownWords(now))
    resumed = undefined
    return now
  }, null)
  const isChanged = () => !!props.editing && edited().trim() !== ownWords(props.editing).trim()
  const cancel = async () => {
    if (!isChanged() || (await discards())) props.onEdited()
  }
  onCleanup(() => {
    void drafts.save(key)
    const { editing: message } = props
    if (!message || !isChanged() || !conversation(props.conversation.id)?.member) return
    void askLeft({ key, message, text: edited() }, props.onBack)
  })

  const change = (value: string) => {
    setAnswer(null)
    used()
    props.onReady(go)
    if (props.editing) {
      setEdited(value)
      return
    }
    write(key, value)
    // What may become a command is not written to anybody.
    if (value.trim() && !beginsCommand(value) && Date.now() - told > 4000) {
      told = Date.now()
      void call('typing', { conversation: props.conversation.id, thread: props.thread }).catch(() => {})
    }
  }
  createEffect(() => {
    const quote = quoted()
    if (quote?.key !== key) return
    setQuoted(null)
    const begun = text().trimEnd()
    change(begun ? `${begun}\n\n${quote.text}` : quote.text)
  })

  /* commands */

  const mayBeCommand = () => !props.editing && beginsCommand(text())
  const [commands, setCommands] = createSignal<Command[] | null>(null)
  createEffect((asked: boolean) => {
    if (asked || !mayBeCommand()) return asked
    // Without the list the worker says what is wrong with a line, once it is sent.
    void commandsOf(props.conversation.id).then(setCommands, () => {})
    return true
  }, false)
  const line = createMemo(() => {
    const all = commands()
    return mayBeCommand() && all ? commandLine(text(), all) : null
  })
  const isWhole = () => {
    const now = line()
    return !now || now.is === 'known'
  }
  const unknown = () => {
    const now = line()
    return now?.is === 'none' ? now.why : null
  }

  /* what completes the last word: the field does not say where its caret is */

  const word = () => (props.editing && text().startsWith('/') ? null : wordAt(text(), text().length))
  createEffect(() => {
    if (word()?.mark === ':' && word()?.query) void askEmoji()
  })
  const choices = createMemo(() => {
    if (!word()) return []
    return choicesFor(
      {
        conversation: props.conversation,
        people: people(),
        conversations: conversations(),
        emoji: emoji(),
        known: known(),
        commands: commands(),
        presence: !!status()?.can.people,
      },
      text(),
      text().length,
    )
  })
  const choose = (choice: Choice) => {
    const from = word()?.start
    if (from !== undefined) change(text().slice(0, from) + choice.insert)
  }
  /* what goes with the words */

  const added = () => (props.editing ? { ask: null, things: [] } : addedIn(key))
  createEffect(() => {
    // Whether there is anything to choose from is asked before somebody looks for it.
    if (status()?.can.things) void readKinds()
  })
  /** What there is to choose in the words, when they ask for it. */
  const offered = createMemo(() =>
    props.editing || added().ask || mayBeCommand() ? null : choicesIn(text(), namesOf(props.conversation.people)),
  )
  const makeIt = () => {
    const ask = offered()
    if (!ask) return
    changeAdded(key, { ask })
    const rest = withoutQuestion(text(), ask, props.conversation.people)
    // Behind a name there is room for the next word: nobody else is offered.
    change(rest && `${rest} `)
  }
  const isAdding = () => sheet() === 'add'
  const Add = () => <Adding field={key} conversation={props.conversation} onDone={() => setSheet(null)} />
  const recorder = useRecorder(props.conversation.id)
  const held = useHeld(props.conversation.id, props.thread, props.onSent)
  const first = () => (props.editing ? undefined : held.held()[0])
  /** Into the field, where the person goes on with it. */
  const changeHeld = async () => {
    const one = first()
    if (!one || !(await held.drop(one))) return
    const begun = text().trimEnd()
    change(begun ? `${begun}\n\n${one.text}` : one.text)
    if (field) iii.ui.focus(field)
  }

  const over = () => {
    const now = answer()
    if (now) return now.words
    return unknown()
  }

  /** The marks that were begun with a button: what is left open is closed when it goes. */
  const begun = new Set<Mark>()
  const finished = () => closed(text(), begun).trim()
  /** Of what goes out, as the worker counts it: an emoji is one letter, not two. */
  const left = () => {
    const goes = text().length > MAX_TEXT / 2 ? finished() : text()
    const said = mayBeCommand() ? saidIn(goes) : goes
    return MAX_TEXT - (said.length > MAX_TEXT / 2 ? [...said].length : said.length)
  }
  const mark = async (which: Mark) => {
    if (which !== 'link') {
      change(withMark(text(), which))
      if (isOn(text(), which)) begun.add(which)
      return
    }
    const on = lastWord(text())
    const address = await iii.ui.prompt({
      title: 'Link',
      message: on ? `“${plain(on) || on}” leads there.` : undefined,
      placeholder: 'https://',
      confirm: 'Add',
      keyboard: 'url',
    })
    if (!address?.trim()) return
    const linked = withLink(text(), address)
    if (linked) change(linked)
    else iii.ui.toast('That is no address.', 'error')
  }

  /* sending */

  /** Whoever tells many people at once is asked before. */
  const mayTell = async (words: string) => {
    const asks = asksBefore(words, props.conversation, people(), !!status()?.can.people)
    return !asks || iii.ui.confirm({ title: asks.title, message: asks.words, confirm: 'Send' })
  }

  const run = async (words: string) => {
    setBusy(true)
    try {
      const ran = await call<Ran>('command::run', { ...at(), text: withEmoji(words, emoji()), ...place() })
      if (textIn(key).trim() === words) write(key, '')
      if (ran.message) props.onSent(ran.message)
      if (ran.say) setAnswer({ words: ran.say, wrong: false })
      if (ran.open) {
        setOpen(ran.open)
        if (props.thread) iii.nav.popToRoot()
      }
      if (ran.leave)
        await act(() => leave({ conversation: props.conversation, left: () => props.thread && iii.nav.popToRoot() }))
    } catch (error) {
      setAnswer({ words: say(error), wrong: true })
    } finally {
      setBusy(false)
    }
  }

  const isSealed = () => props.conversation.kind !== 'open' && !props.editing
  const go = () => void (recorder.on() ? sendSpoken() : send())
  let asking = false
  const send = async (asText = false) => {
    if (!ready() && !(asText && text().trim() && !busy() && left() >= 0)) return
    const editing = props.editing
    if (!editing && files().length > 0) {
      // It goes by itself once they are there, with what is written by then.
      setBusy(true)
      const there = await allThere(key)
      setBusy(false)
      // What was written meanwhile may be too long.
      if (!there || left() < 0) return
    }
    const words = finished()
    const both = !!props.thread && also()
    if (!editing) {
      // A second press while the question stands asks nothing more.
      if (asking) return
      asking = true
      const may = await mayTell(words)
      asking = false
      if (!may) return
      if (mayBeCommand() && !asText && readCommand(words)) {
        await run(words)
        return
      }
    }
    const took = editing ? null : takeFiles(key)
    const { ask, things } = added()
    if (took && !words && took.files.length === 0 && !ask && things.length === 0) return
    const carried = editing ? null : takeAdded(key)
    setBusy(true)
    begun.clear()
    if (!editing) {
      write(key, '')
      setAlso(false)
    }
    try {
      if (editing) {
        await call('message::edit', { message: editing.id, text: words })
        props.onEdited()
      } else {
        const { message } = await call<{ message: Message }>('message::send', {
          conversation: props.conversation.id,
          thread: props.thread,
          text: words,
          ...(took?.files.length ? { files: took.files } : {}),
          ...(ask ? { ask: { ...ask, question: ask.question.trim(), options: ask.options.map((o) => o.trim()) } } : {}),
          ...(things.length > 0 ? { things } : {}),
          ...(both ? { also: true } : {}),
        })
        props.onSent(message.id)
      }
    } catch (error) {
      iii.ui.toast(silent() ? `${silent()} Your words stay here.` : say(error), 'error')
      // What the person wrote is not lost, and does not run over what they wrote since.
      if (!editing) {
        took?.back()
        carried?.back()
        change(text() ? `${words}\n${text()}` : words)
        setAlso(both)
      }
    } finally {
      setBusy(false)
      // The others take a sign that comes right after the message for one about it: the next one goes in 2 s.
      told = Date.now() - 2000
    }
  }

  /** A voice message goes by itself: what stands in the field stays there. Words go into the field. */
  const sendSpoken = async () => {
    const ended = await recorder.end()
    if (!ended) return
    if (!ended.voice) {
      recorder.close()
      if (ended.text) change([text().trimEnd(), ended.text].filter(Boolean).join(' '))
      return
    }
    recorder.setBusy(true)
    try {
      const { message } = await call<{ message: Message }>('message::send', {
        conversation: props.conversation.id,
        thread: props.thread,
        text: '',
        voice: ended.voice,
        ...(props.thread && also() ? { also: true } : {}),
      })
      recorder.close()
      setAlso(false)
      props.onSent(message.id)
    } catch (error) {
      recorder.setBusy(false)
      recorder.setNote(say(error))
    }
  }

  const sendLater = async (at_: number) => {
    const typed = text().trim()
    setSheet(null)
    if (!typed) return
    await act(async () => {
      const words = finished()
      if (!(await mayTell(words))) return
      await call('schedule::add', { ...at(), text: words, at: at_, ...place() })
      begun.clear()
      if (textIn(key).trim() === typed) write(key, '')
    }, `send later ${key}`)
  }
  const pickLater = async () => {
    setSheet(null)
    const moment = await pickTime({
      title: 'Send later',
      subject: plain(text().trim().split('\n')[0]),
      button: 'Send later',
      says: 'Goes out {when}.',
      note: NEEDS_A_MACHINE,
      purpose: 'send',
    })
    if (moment) await sendLater(moment.at)
  }

  let field: NodeRef | undefined
  const mention = () => {
    change(`${text()}${/\S$/.test(text()) ? ' ' : ''}@`)
    if (field) iii.ui.focus(field)
  }
  const hasMore = () => files().length > 0 || !!added().ask || added().things.length > 0
  /** Only words can wait: a file would be gone from here by then. */
  const mayWait = () => text().trim() !== '' && !mayBeCommand() && !hasMore()

  const waits = () => goesOut(waitsIn(scheduled(), props.conversation.id, props.thread))
  const files = () => (props.editing ? [] : filesIn(key))
  /** What makes the page's foot tall. The field grows with its words, nobody says when: every few letters may do it. */
  const stands = createMemo(() => {
    const { ask, things } = added()
    const parts = [
      !!props.editing,
      !!waits(),
      !!over(),
      formatting(),
      files().length + things.length > 0,
      !!offered(),
      ask && canAsk(ask),
      ask,
      recorder.on(),
      recorder.words().length > 0,
      sheet() === 'add',
    ].map((is) => Number(!!is))
    const some = `${choices().length} ${first()?.id ?? ''}`
    const [letters, lines] = [text().length, text().split('\n').length]
    const isTall = letters > 50 || lines > 2
    if (!isTall && some === '0 ' && !parts.some(Boolean)) return ''
    return [...parts, some, isTall ? `${lines} ${Math.ceil(letters / 8)}` : ''].join('')
  })
  createEffect(() => {
    const what = stands()
    props.onUnder(what)
    // Once more when it has been drawn: only then is the field as tall as its words.
    const drawn = setTimeout(() => what && props.onUnder(`${what} drawn`), 80)
    onCleanup(() => clearTimeout(drawn))
  })
  const ready = () =>
    !busy() &&
    (text().trim() !== '' || !!props.editing?.forward || hasMore()) &&
    !files().some((f) => f.error) &&
    (!added().ask || canAsk(added().ask as Asking)) &&
    left() >= 0 &&
    isWhole()
  props.onReady(go)
  return (
    <Column gap={8} padding={[8, props.side]}>
      <Paused conversation={props.conversation} />
      <Show when={!props.editing && waits()}>
        <Row gap={8} align="center">
          <Icon name="clock" size={14} tone="muted" />
          <Text
            testTag="goes-out"
            role="small"
            tone="secondary"
            weight={1}
            text={waits()}
            onPress={() => void iii.nav.push('drafts', { tab: 'scheduled' })}
          />
          <Icon name="chevron-right" size={14} tone="faint" />
        </Row>
      </Show>
      <Show when={over()}>
        <Row gap={8} align="center">
          <Text
            testTag="over"
            role="small"
            tone={answer()?.wrong ? 'warning' : 'muted'}
            weight={1}
            text={over() ?? ''}
          />
          <Show when={!answer() && unknown()}>
            <Button testTag="as-message" small onPress={() => void send(true)}>
              Send as a message
            </Button>
          </Show>
        </Row>
      </Show>
      <Show when={choices().length > 0}>
        <Offer mark={word()?.mark ?? ''} choices={choices()} onChoose={choose} />
      </Show>
      <Show when={first()}>
        {(one) => (
          <HeldTray
            of={one()}
            more={held.held().length - 1}
            onSend={() => void held.send(one())}
            onChange={() => void changeHeld()}
            onDrop={() => void held.drop(one())}
          />
        )}
      </Show>
      {/* On a computer it stands over the button; the app has nothing that floats. On a phone it comes from below. */}
      <Show when={isAdding() && hasHeads()}>
        <Card testTag="adding" width={394} padding={7} alignSelf="start">
          <Add />
        </Card>
      </Show>
      <Box>
        <Show when={isSealed() && me()}>{(who) => <Tray who={who()} icon="lock" rule="Encrypted end to end" />}</Show>
        <Column gap={0} width={-1}>
          <Show when={isSealed()}>
            <UnderTray />
          </Show>
          <Card padding={[10, 10, 8, 10]} gap={6}>
            <Show when={props.editing}>
              <Row gap={8} align="center">
                <Icon name="pencil" size={14} tone="muted" />
                <Text role="small" tone="secondary" weight={1}>
                  Editing your message
                </Text>
                <Button testTag="cancel-edit" small kind="ghost" onPress={() => void cancel()}>
                  Cancel
                </Button>
              </Row>
            </Show>
            <Show
              when={!recorder.on()}
              fallback={
                <Speaking
                  of={recorder}
                  send={
                    <Button
                      testTag="send-spoken"
                      small
                      width={BOX}
                      height={BOX}
                      a11yLabel={recorder.as() === 'voice' ? 'Send' : 'Put the words into the message'}
                      icon="arrow-up"
                      kind="primary"
                      loading={recorder.busy()}
                      onPress={() => void sendSpoken()}
                    />
                  }
                />
              }
            >
              <Show when={added().ask}>
                {(ask) => (
                  <AskCard
                    of={ask()}
                    room={room()}
                    onChange={(next) => changeAdded(key, { ask: next })}
                    onOut={() => changeAdded(key, { ask: null })}
                  />
                )}
              </Show>
              <Words
                testTag={props.thread ? 'reply' : 'message'}
                ref={(node) => {
                  field = node
                }}
                placeholder={
                  props.thread
                    ? 'Reply in the thread'
                    : `Message ${props.conversation.kind === 'direct' ? '' : '#'}${props.conversation.title}`
                }
                value={text()}
                onChange={(typed) => change(goesOn(text(), typed))}
              />
              <Show when={offered()}>
                {(ask) => <MakeIt options={room() > 500 ? ask().options : []} onPress={makeIt} />}
              </Show>
              <Show when={files().length + added().things.length > 0}>
                <Scroll testTag="attached" axis="horizontal" gap={8}>
                  <Index each={files()}>
                    {(f) => <Going of={f()} width={fileWidth(room())} onOut={() => takeOut(key, f().id)} />}
                  </Index>
                  <For each={added().things}>
                    {(thing, at) => (
                      <GoingThing of={thing} at={at()} width={fileWidth(room())} onOut={() => dropThing(key, thing)} />
                    )}
                  </For>
                </Scroll>
              </Show>
              <Show when={formatting() && choices().length === 0}>
                <Scroll testTag="formatting" axis="horizontal" gap={8}>
                  <For each={MARKS}>
                    {({ mark: which, label }) => (
                      <Chip
                        testTag={`mark-${which}`}
                        text={label}
                        selected={isOn(text(), which)}
                        onPress={() => void mark(which)}
                      />
                    )}
                  </For>
                </Scroll>
              </Show>
              <Row align="center">
                <Show when={!props.editing}>
                  <Button
                    testTag="attach"
                    small
                    kind={isAdding() ? 'primary' : 'outline'}
                    icon={isAdding() ? 'x' : 'plus'}
                    a11yLabel="Add to the message"
                    width={BOX}
                    height={BOX}
                    onPress={() => {
                      if (!isAdding()) void readKinds()
                      setSheet(isAdding() ? null : 'add')
                    }}
                  />
                </Show>
                <IconButton
                  testTag="format"
                  icon="case-sensitive"
                  label="Formatting"
                  size={tool()}
                  active={formatting()}
                  onPress={() => setFormatting((on) => !on)}
                />
                <IconButton
                  testTag="add-emoji"
                  icon="heart"
                  label="Emoji"
                  size={tool()}
                  onPress={() => setSheet('emoji')}
                />
                <IconButton testTag="mention" icon="at-sign" label="Mention somebody" size={tool()} onPress={mention} />
                <Show when={!props.editing && status()?.can.voice}>
                  <IconButton
                    testTag="speak"
                    icon="mic"
                    label="Record a voice message"
                    size={tool()}
                    onPress={() => void recorder.begin()}
                  />
                </Show>
                <Text
                  testTag="left"
                  visible={left() < MAX_TEXT / 5}
                  role="small"
                  tone={left() < 0 ? 'danger' : 'muted'}
                  weight={1}
                  maxLines={1}
                  text={`${left()} left`}
                />
                <Spacer visible={left() >= MAX_TEXT / 5} weight={1} />
                <Show when={!props.editing}>
                  <IconButton
                    testTag="wait"
                    icon="chevron-up"
                    label="Send later"
                    size={tool()}
                    enabled={mayWait()}
                    onPress={() => setSheet('later')}
                  />
                </Show>
                <Button
                  testTag={props.thread ? 'send-reply' : 'send'}
                  small
                  width={BOX}
                  height={BOX}
                  a11yLabel={props.editing ? 'Save' : 'Send'}
                  icon={props.editing ? 'check' : 'arrow-up'}
                  kind={ready() ? 'primary' : 'outline'}
                  enabled={ready()}
                  onPress={() => void send()}
                />
              </Row>
            </Show>
          </Card>
        </Column>
      </Box>
      <Show when={props.thread && !props.editing}>
        <Checkbox
          testTag="also"
          text={
            props.conversation.kind === 'direct'
              ? 'Also send to the conversation'
              : `Also send to #${props.conversation.title}`
          }
          checked={also()}
          onChange={setAlso}
        />
      </Show>
      <EmojiSheet
        testTag="emoji"
        each="emoji"
        title="Emoji"
        open={sheet() === 'emoji'}
        onPick={(one) => {
          setSheet(null)
          change(`${text()}${/\S$/.test(text()) ? ' ' : ''}${one} `)
        }}
        onDismiss={() => setSheet(null)}
      />
      <Sheet testTag="add" open={isAdding() && !hasHeads()} title="Add to the message" onDismiss={() => setSheet(null)}>
        <Show when={isAdding() && !hasHeads()}>
          <Add />
        </Show>
      </Sheet>
      <Sheet testTag="send-later" open={sheet() === 'later'} title="Send later" onDismiss={() => setSheet(null)}>
        <Show when={sheet() === 'later'}>
          <Column gap={12}>
            <Text role="small" tone="muted" text={NEEDS_A_MACHINE} />
            <WhenChips
              purpose="send"
              onChoose={(moment) => void (moment && sendLater(moment.at))}
              onPick={() => void pickLater()}
            />
          </Column>
        </Show>
      </Sheet>
    </Column>
  )
}
