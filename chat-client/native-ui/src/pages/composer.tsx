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
  type FieldKey,
  For,
  Icon,
  IconButton,
  Index,
  iii,
  type JSX,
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
import { format, type Mark, marksAt, withoutEmpty } from '../../../ui/src/format'
import { goesOut, NEEDS_A_MACHINE, waitsIn } from '../../../ui/src/later'
import { plain } from '../../../ui/src/plain'
import { Adding } from '../add'
import type { Command, Conversation, Message, Ran } from '../api'
import { act, call, say, silent } from '../api'
import { allThere, canAttach, filesIn, take, takeFiles, takeOut, takes } from '../attached'
import { useCaret } from '../caret'
import { leave } from '../conversation-actions'
import { draws13 } from '../drawn'
import { askEmoji, known } from '../emoji'
import { EmojiSheet } from '../emoji-sheet'
import { AskCard, fileWidth, Going, GoingThing, HeldTray, MakeIt, Offer, Signs, Tray, UnderTray, Words } from '../field'
import { discards, type Field } from '../half-done'
import { useHeld } from '../held'
import { looksOf } from '../looks'
import { closed, goesOn, isOn, lastWord, MARKS, withLink, withMark } from '../marks'
import { used } from '../own'
import { isComputer, isWide, joined } from '../parts'
import { Paused } from '../paused'
import { namesOf, withoutQuestion } from '../question'
import { quoted, setQuoted } from '../quote'
import { conversations, me, people, setOpen, status } from '../state'
import { addedIn, change as changeAdded, dropThing, readKinds, takeAdded } from '../things'
import { newId } from '../uuid'
import { Speaking } from '../voice'
import { pickTime, place, WhenChips } from '../when'
import { commandsOf, drafts, emoji, scheduled, textIn, write } from '../writing'

/** The buttons under the words: five and the one that sends fit a small phone, each wide enough for a thumb. */
const TOOL = 42
/** What stands in a box of its own: what adds to a message, and what sends it. */
const BOX = 40

/** Whether what follows stands in a block of code, where Enter is a new line. */
const inCode = (before: string) => (before.match(/^\s*(?:```|~~~)/gm)?.length ?? 0) % 2 === 1

/** A message has up to so many letters; the worker refuses more. */
const MAX_TEXT = 12_000

/**
 * What did not go, by its field. The same once more is the same message: it may have gone, and only the answer to it was
 * lost.
 */
const tried = new Map<string, { what: string; id: string }>()
function idOf(key: string, what: string): string {
  const before = tried.get(key)
  const now = before?.what === what ? before : { what, id: newId() }
  tried.set(key, now)
  return now.id
}

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  /** The room at each side: the page's own. */
  side: number
  /** How wide the column is that it stands in. */
  column: number
  /** What stands in it besides its words. */
  of: Field
  onSent: (message: string) => void
  /** What the person wrote last: the arrow up in an empty field changes it. */
  lastOwn: () => Message | undefined
  /** Given what sends it, for the page's own keys, and again as it is written in: two may be on one page. */
  onReady: (send: () => void) => void
}) {
  const key = props.thread ?? props.conversation.id
  const at = () => ({ conversation: props.conversation.id, ...(props.thread ? { thread: props.thread } : {}) })
  const { editing, edited, setEdited, also, setAlso, recorder } = props.of
  const [busy, setBusy] = createSignal(false)
  /** What came of a command, or why it was not done: it stands there until something is written. */
  const [answer, setAnswer] = createSignal<{ words: string; wrong: boolean } | null>(null)
  const [formatting, setFormatting] = createSignal(false)
  const [sheet, setSheet] = createSignal<'emoji' | 'later' | 'add' | null>(null)
  const text = () => (editing() ? edited() : textIn(key))
  /** How wide it is inside, without its edge and the room beside that. */
  const room = () => props.column - 2 * props.side - 22
  /** Up to five of them between the first button and the last, which the smallest phones have less room for. */
  const tool = () => Math.min(TOOL, Math.floor((room() - 2 * BOX) / (isWide() ? 5 : 4)))
  let told = 0
  drafts.place(key, props.conversation.id, props.thread)
  const cancel = async () => {
    if (!props.of.isChanged() || (await discards())) props.of.edit(null)
  }
  onCleanup(() => void drafts.save(key))

  const change = (value: string) => {
    tried.delete(key)
    setAnswer(null)
    used()
    props.onReady(go)
    if (editing()) {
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
  const { written, write: put, insert, typed, value } = useCaret(text, change)
  createEffect(() => {
    const quote = quoted()
    if (quote?.key !== key) return
    setQuoted(null)
    const begun = text().trimEnd()
    change(begun ? `${begun}\n\n${quote.text}` : quote.text)
  })

  /* commands */

  const mayBeCommand = () => !editing() && beginsCommand(text())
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

  /* what completes the word at the caret */

  const word = createMemo(() => {
    const { text: now, from, to } = written()
    return from !== to || (editing() && now.startsWith('/')) ? null : wordAt(now, from)
  })
  /** The word whose list the person sent away. */
  const [hidden, setHidden] = createSignal<string | null>(null)
  const wordKey = () => {
    const now = word()
    return now ? `${now.start}${now.mark}` : null
  }
  createEffect(() => {
    if (wordKey() !== hidden()) setHidden(null)
  })
  createEffect(() => {
    if (word()?.mark === ':' && word()?.query) void askEmoji()
  })
  const choices = createMemo(() => {
    if (!word() || wordKey() === hidden()) return []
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
      written().from,
    )
  })
  const choose = (choice: Choice | undefined) => {
    const start = word()?.start
    if (start === undefined || !choice) return
    const { text: now, to } = written()
    const upTo = now.slice(0, start) + choice.insert
    put({ text: upTo + now.slice(to), from: upTo.length, to: upTo.length })
  }
  /** The one that the arrows are at. */
  const [walked, setAt] = createSignal(0)
  const picked = () => Math.min(walked(), choices().length - 1)
  createEffect(() => {
    choices()
    setAt(0)
  })

  /* what goes with the words */

  const added = () => (editing() ? { ask: null, things: [] } : addedIn(key))
  createEffect(() => {
    // Whether there is anything to choose from is asked before somebody looks for it.
    if (status()?.can.things) void readKinds()
  })
  /** What there is to choose in the words, when they ask for it. */
  const offered = createMemo(() =>
    editing() || added().ask || mayBeCommand() ? null : choicesIn(text(), namesOf(props.conversation.people)),
  )
  const makeIt = () => {
    const ask = offered()
    if (!ask) return
    const rest = withoutQuestion(text(), ask, props.conversation.people)
    changeAdded(key, { ask, from: { text: text(), left: rest } })
    // Behind a name there is room for the next word: nobody else is offered.
    change(rest && `${rest} `)
    // The answers and the keyboard do not go together on a phone.
    if (!isComputer() && field) iii.ui.focus(field, false)
  }
  /** The words it was made of come back, unless others were written since. */
  const dropAsk = () => {
    const { from } = added()
    changeAdded(key, { ask: null, from: null })
    if (from && text().trim() === from.left) change(from.text)
  }
  /** The answers that the person wants to stay words. */
  const [refused, setRefused] = createSignal('')
  const makes = () => {
    const ask = offered()
    return ask && ask.options.join('\n') !== refused() ? ask : null
  }
  const isAdding = () => sheet() === 'add'
  const Add = () => <Adding field={key} conversation={props.conversation} onDone={() => setSheet(null)} />
  const held = useHeld(props.conversation.id, props.thread, props.onSent)
  const first = () => (editing() ? undefined : held.held()[0])
  const sendHeld = async () => {
    const one = first()
    if (one && (await mayTell(one.text))) await held.send(one)
  }
  /** Into the field, where the person goes on with it. */
  const changeHeld = async () => {
    const one = first()
    if (!one) return
    const isGone = await held.drop(one, () => {
      const begun = text().trimEnd()
      if (!begun.endsWith(one.text.trimEnd())) change(begun ? `${begun}\n\n${one.text}` : one.text)
    })
    if (isGone && field) iii.ui.focus(field)
  }

  const over = () => {
    const now = answer()
    if (now) return now.words
    return unknown()
  }

  /** The marks that were begun with a button: what is left open is closed when it goes. */
  const begun = new Set<Mark>()
  const finished = () => (draws13() ? withoutEmpty(written()) : closed(text(), begun)).trim()
  /** Of what goes out, as the worker counts it: an emoji is one letter, not two. */
  const left = () => {
    const goes = text().length > MAX_TEXT / 2 ? finished() : text()
    const said = mayBeCommand() ? saidIn(goes) : goes
    return MAX_TEXT - (said.length > MAX_TEXT / 2 ? [...said].length : said.length)
  }
  const mark = async (which: Mark) => {
    const { text: all, from, to } = written()
    if (which !== 'link' && draws13()) {
      const next = format(written(), which)
      // It steps out of the mark: the app moves the caret only with other words.
      const isOut = next.text === all && from === to
      put(
        isOut
          ? { text: `${all.slice(0, next.from)} ${all.slice(next.from)}`, from: next.from + 1, to: next.from + 1 }
          : next,
      )
      return
    }
    if (which !== 'link') {
      change(withMark(all, which))
      if (isOn(text(), which)) begun.add(which)
      return
    }
    const upTo = all.slice(0, to)
    const on = all.slice(from, to).replace(/\s+/g, ' ').trim() || lastWord(upTo)
    const address = await iii.ui.prompt({
      title: 'Link',
      message: on ? `“${plain(on) || on}” leads there.` : undefined,
      placeholder: 'https://',
      confirm: 'Add',
      keyboard: 'url',
    })
    if (!address?.trim()) return
    const linked = withLink(upTo, address, all.slice(from, to) || on)
    if (linked) put({ text: linked + all.slice(to), from: linked.length, to: linked.length })
    else iii.ui.toast('That is no address.', 'error')
  }

  /* sending */

  let asking = false
  /** Whoever tells many people at once is asked before. A second press while the question stands asks nothing more. */
  const mayTell = async (words: string) => {
    if (asking) return false
    const asks = asksBefore(words, props.conversation, people(), !!status()?.can.people)
    if (!asks) return true
    asking = true
    const may = await iii.ui.confirm({ title: asks.title, message: asks.words, confirm: 'Send' })
    asking = false
    return may
  }

  const run = async (words: string) => {
    setBusy(true)
    try {
      const line = { ...at(), text: withEmoji(words, emoji()), ...place() }
      const ran = await call<Ran>('command::run', { ...line, id: idOf(key, words) })
      tried.delete(key)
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

  const isSealed = () => props.conversation.kind !== 'open' && !editing()
  const go = () => void (recorder.on() ? sendSpoken() : send())
  const send = async (asText = false) => {
    const may = () => ready() || (asText && text().trim() !== '' && !busy() && left() >= 0)
    if (!may()) return
    const edits = editing()
    if (!edits && files().length > 0) {
      // It goes by itself once they are there, with what is written by then.
      setBusy(true)
      const there = await allThere(key)
      setBusy(false)
      // What was written meanwhile may be too long, and a question not whole any more: that stands there.
      if (!there || !may()) return
    }
    const words = finished()
    const both = !!props.thread && also()
    if (!edits) {
      if (!(await mayTell(words))) return
      if (mayBeCommand() && !asText && readCommand(words)) {
        await run(words)
        return
      }
    }
    const took = edits ? null : takeFiles(key)
    const { ask, things } = added()
    if (took && !words && took.files.length === 0 && !ask && things.length === 0) return
    const carried = edits ? null : takeAdded(key)
    const goes = {
      conversation: props.conversation.id,
      thread: props.thread,
      text: words,
      ...(took?.files.length ? { files: took.files } : {}),
      ...(ask ? { ask: { ...ask, question: ask.question.trim(), options: ask.options.map((o) => o.trim()) } } : {}),
      ...(things.length > 0 ? { things } : {}),
      ...(both ? { also: true } : {}),
    }
    setBusy(true)
    begun.clear()
    if (!edits) {
      write(key, '')
      setAlso(false)
    }
    try {
      if (edits) {
        await call('message::edit', { message: edits.id, text: words })
        props.of.edit(null)
      } else {
        const { message } = await call<{ message: Message }>('message::send', {
          ...goes,
          id: idOf(key, JSON.stringify(goes)),
        })
        tried.delete(key)
        props.onSent(message.id)
      }
    } catch (error) {
      iii.ui.toast(silent() ? `${silent()} Your words stay here.` : say(error), 'error')
      // What the person wrote is not lost, and does not run over what they wrote since.
      if (!edits) {
        took?.back()
        carried?.back()
        write(key, text() ? `${words}\n${text()}` : words)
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
      change(joined(' ', text().trimEnd(), ended.text ?? ''))
      return
    }
    recorder.setBusy(true)
    try {
      const { message } = await call<{ message: Message }>('message::send', {
        conversation: props.conversation.id,
        thread: props.thread,
        text: '',
        id: recorder.message(),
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
    insert('@', true)
    if (field) iii.ui.focus(field)
  }
  const hasMore = () => files().length > 0 || !!added().ask || added().things.length > 0
  /** Only words can wait: a file would be gone from here by then. */
  const mayWait = () => text().trim() !== '' && !mayBeCommand() && !hasMore()

  const waits = () => goesOut(waitsIn(scheduled(), props.conversation.id, props.thread))
  const files = () => (editing() ? [] : filesIn(key))
  /** What makes the page's foot tall. The field grows with its words, nobody says when: every few letters may do it. */
  const stands = createMemo(() => {
    const { ask, things } = added()
    const parts = [
      !!editing(),
      !!waits(),
      !!over(),
      formatting(),
      files().length + things.length > 0,
      !!offered(),
      ask && canAsk(ask),
      ask,
      recorder.on(),
      recorder.words().length > 0,
      !draws13() && sheet() === 'add',
    ].map((is) => Number(!!is))
    // What lies over the page takes no room in it.
    const some = `${draws13() ? 0 : choices().length} ${first()?.id ?? ''}`
    const [letters, lines] = [text().length, text().split('\n').length]
    const isTall = letters > 50 || lines > 2
    if (!isTall && some === '0 ' && !parts.some(Boolean)) return ''
    return [...parts, some, isTall ? `${lines} ${Math.ceil(letters / 8)}` : ''].join('')
  })
  createEffect(() => {
    const what = stands()
    props.of.setStands(what)
    // Once more when it has been drawn: only then is the field as tall as its words.
    const drawn = setTimeout(() => what && props.of.setStands(`${what} drawn`), 80)
    onCleanup(() => clearTimeout(drawn))
  })
  const ready = () =>
    !busy() &&
    (text().trim() !== '' || !!editing()?.forward || hasMore()) &&
    !files().some((f) => f.error) &&
    (!added().ask || canAsk(added().ask as Asking)) &&
    left() >= 0 &&
    isWhole()
  props.onReady(go)

  /* how it is drawn */

  const marks = createMemo(() => marksAt(written()))
  const looks = createMemo(() => (draws13() ? looksOf(text()) : []))
  const keys = (): FieldKey[] | null => {
    if (choices().length > 0) return ['arrowup', 'arrowdown', 'enter', 'tab', 'escape']
    if (makes()) return ['tab', 'escape']
    return editing() ? ['escape'] : text() ? null : ['arrowup']
  }
  const onKey = (pressed: FieldKey) => {
    const many = choices().length
    if (many > 0) {
      if (pressed === 'arrowdown') setAt((picked() + 1) % many)
      else if (pressed === 'arrowup') setAt((picked() + many - 1) % many)
      else if (pressed === 'escape') setHidden(wordKey())
      else choose(choices()[picked()])
    } else if (makes()) {
      if (pressed === 'tab') makeIt()
      // From here on Tab leaves the field again.
      else if (pressed === 'escape') setRefused(makes()?.options.join('\n') ?? '')
    } else if (pressed === 'escape') void cancel()
    else if (pressed === 'arrowup' && !text()) {
      const own = props.lastOwn()
      if (own) props.of.edit(own)
    }
  }
  /** The field's card has no room of its own in a newer app: what stands in it brings it. */
  const inset = (over: number, under = 0): [number, number, number, number] | null =>
    draws13() ? [over, 10, under, 10] : null
  const offer = (): JSX.Element => (
    <Show when={choices().length > 0}>
      <Offer mark={word()?.mark ?? ''} choices={choices()} picked={picked()} onChoose={choose} />
    </Show>
  )
  const adding = (): JSX.Element => (
    <Show when={isAdding() && isComputer()}>
      <Card testTag="adding" kind={draws13() ? 'raised' : 'card'} width={394} padding={7} alignSelf="start">
        <Add />
      </Card>
    </Show>
  )
  return (
    <Column gap={8} padding={[8, props.side]}>
      <Paused conversation={props.conversation} />
      <Show when={!editing() && waits()}>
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
      <Show when={!draws13()}>{offer()}</Show>
      <Show when={first()}>
        {(one) => (
          <HeldTray
            of={one()}
            more={held.held().length - 1}
            onSend={() => void sendHeld()}
            onChange={() => void changeHeld()}
            onDrop={() => void held.drop(one())}
          />
        )}
      </Show>
      {/* On a computer it stands over the button, and on a phone it comes from below. */}
      <Show when={!draws13()}>{adding()}</Show>
      <Box
        testTag="around-field"
        above={<Show when={draws13()}>{offer()}</Show>}
        onDismiss={() => setHidden(wordKey())}
      >
        <Show when={isSealed() && me()}>{(who) => <Tray who={who()} icon="lock" rule="Encrypted end to end" />}</Show>
        <Column gap={0} width={-1}>
          <Show when={isSealed()}>
            <UnderTray />
          </Show>
          <Card kind={draws13() ? 'raised' : 'card'} padding={draws13() ? 0 : [10, 10, 8, 10]} gap={draws13() ? 0 : 6}>
            <Show when={editing()}>
              <Row gap={8} align="center" padding={inset(8)}>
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
                <Column gap={6} padding={inset(10, 8)}>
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
                </Column>
              }
            >
              <Show when={added().ask}>
                {(ask) => (
                  <Column gap={draws13() ? 8 : 6} padding={inset(10)}>
                    <AskCard
                      of={ask()}
                      room={room()}
                      onChange={(next) => changeAdded(key, { ask: next })}
                      onOut={dropAsk}
                    />
                  </Column>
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
                value={value()}
                look={looks()}
                keys={keys()}
                takesFiles={!editing() && canAttach() ? { ...takes(key), max: Math.max(1, takes(key).max) } : null}
                onChange={(now) => change(goesOn(text(), now))}
                onType={typed}
                onKey={onKey}
                onSubmit={() => (inCode(text().slice(0, written().from)) ? insert('\n') : go())}
                onFiles={(files, refused) => take(key, props.conversation.id, files, refused)}
              />
              <Show when={makes()}>
                {(ask) => (
                  <Column padding={inset(2, 6)}>
                    <MakeIt options={room() > 500 ? ask().options : []} onPress={makeIt} />
                  </Column>
                )}
              </Show>
              <Show when={files().length + added().things.length > 0}>
                <Scroll testTag="attached" axis="horizontal" gap={8} padding={inset(2, 6)}>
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
              <Show when={formatting() && (draws13() || choices().length === 0)}>
                <Scroll testTag="formatting" axis="horizontal" gap={draws13() ? 2 : 8} padding={inset(2, 6)}>
                  <Show when={!draws13()} fallback={<Signs on={marks()} onMark={(which) => void mark(which)} />}>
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
                  </Show>
                </Scroll>
              </Show>
              <Row align="center" padding={inset(2, 10)}>
                <Show when={!editing()}>
                  <Box
                    testTag="around-add"
                    above={<Show when={draws13()}>{adding()}</Show>}
                    onDismiss={() => isComputer() && setSheet(null)}
                  >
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
                  </Box>
                </Show>
                <IconButton
                  testTag="format"
                  icon="case-sensitive"
                  label="Formatting"
                  size={tool()}
                  active={formatting()}
                  onPress={() => setFormatting((on) => !on)}
                />
                <Show
                  when={draws13()}
                  fallback={
                    // The icons of an older app have no face.
                    <Text
                      testTag="add-emoji"
                      text="🙂"
                      a11yLabel="Emoji"
                      size={18}
                      align="center"
                      width={tool()}
                      padding={[7, 0]}
                      onPress={() => setSheet('emoji')}
                    />
                  }
                >
                  <IconButton
                    testTag="add-emoji"
                    icon="smile"
                    label="Emoji"
                    size={tool()}
                    onPress={() => setSheet('emoji')}
                  />
                </Show>
                {/* On a phone the keyboard has it, one touch away. */}
                <Show when={isWide()}>
                  <IconButton
                    testTag="mention"
                    icon="at-sign"
                    label="Mention somebody"
                    size={tool()}
                    onPress={mention}
                  />
                </Show>
                <Show when={!editing() && status()?.can.voice}>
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
                <Show when={!editing()}>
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
                  a11yLabel={editing() ? 'Save' : 'Send'}
                  icon={editing() ? 'check' : 'arrow-up'}
                  kind={ready() ? 'primary' : 'outline'}
                  enabled={ready()}
                  onPress={() => void send()}
                />
              </Row>
            </Show>
          </Card>
        </Column>
      </Box>
      <Show when={props.thread && !editing()}>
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
          insert(`${one} `, true)
        }}
        onDismiss={() => setSheet(null)}
      />
      <Sheet
        testTag="add"
        open={isAdding() && !isComputer()}
        title="Add to the message"
        onDismiss={() => setSheet(null)}
      >
        <Show when={isAdding() && !isComputer()}>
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
