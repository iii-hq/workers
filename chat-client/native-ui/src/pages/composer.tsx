/** The field to write in, of a conversation and of a thread, and what stands over it. */
import {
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
  Image,
  Index,
  iii,
  onCleanup,
  Row,
  Scroll,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { commandLine, readCommand } from '../../../ui/src/commands'
import { asksBefore, type Choice, choicesFor, peopleWords, wordAt } from '../../../ui/src/complete'
import { withEmoji } from '../../../ui/src/emoji'
import type { Mark } from '../../../ui/src/format'
import { goesOut, NEEDS_A_MACHINE, waitsIn } from '../../../ui/src/later'
import type { Command, Conversation, Message, Ran } from '../api'
import { act, call, say } from '../api'
import { type Attached, allThere, attach, canAttach, filesIn, takeFiles, takeOut } from '../attached'
import { leave } from '../conversation-actions'
import { askEmoji, findEmoji, type Known } from '../emoji'
import { EmojiSheet } from '../emoji-sheet'
import { isOn, lastWord, MARKS, withLink, withMark } from '../marks'
import { used } from '../own'
import { Paused } from '../paused'
import { quoted, setQuoted } from '../quote'
import { fileIcon, size } from '../rows'
import { conversations, people, setOpen, status } from '../state'
import { pickTime, place, WhenChips } from '../when'
import { commandsOf, drafts, emoji, scheduled, textIn, write } from '../writing'

/** What a chip says: the field is narrow, so only what tells one from another. */
const chip = (c: Choice) => {
  if (c.person) return `@${c.label}`
  if (c.tells !== undefined) return `${c.label}, ${peopleWords(c.tells)}`
  if (c.emoji) return `${c.emoji} ${c.label.replace(/:/g, '')}`
  return c.command ? c.label.split(' ')[0] : c.label
}

/** Under the name that was begun, for one has several. */
const emojiChoice = ({ emoji, names }: Known, begun: string): Choice => ({
  key: emoji,
  insert: `${emoji} `,
  label: names.find((name) => name.startsWith(begun)) ?? names[0],
  hint: '',
  emoji,
})

/** A file on its way into the message. */
function Waiting(props: { of: Attached; onOut: () => void }) {
  const how = () => {
    const { error, file, part, size: bytes } = props.of
    return error ?? (file ? size(bytes) : `${Math.round(part * 100)}%`)
  }
  return (
    <Card testTag={`attached-${props.of.id}`} padding={[6, 4, 6, 8]} width={220}>
      <Row gap={8} align="center">
        <Show
          when={props.of.preview}
          fallback={
            <Icon
              name={props.of.error ? 'circle-alert' : fileIcon(props.of)}
              size={18}
              tone={props.of.error ? 'danger' : 'muted'}
            />
          }
        >
          <Image src={props.of.preview ?? ''} width={36} height={36} radius={6} fit="cover" a11yLabel="Picture" />
        </Show>
        <Column gap={0} weight={1}>
          <Text role="smallStrong" maxLines={1} overflow="middle" text={props.of.name} />
          <Text testTag="how" role="small" tone={props.of.error ? 'danger' : 'faint'} maxLines={2} text={how()} />
        </Column>
        <IconButton
          testTag={`take-out-${props.of.id}`}
          icon="x"
          label={`Take ${props.of.name} out`}
          size={32}
          tone="faint"
          onPress={props.onOut}
        />
      </Row>
    </Card>
  )
}

export function Composer(props: {
  conversation: Conversation
  thread: string | null
  editing: Message | null
  onEdited: () => void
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
  const [sheet, setSheet] = createSignal<'emoji' | 'later' | null>(null)
  const text = () => (props.editing ? edited() : textIn(key))
  let told = 0
  drafts.place(key, props.conversation.id, props.thread)
  onCleanup(() => void drafts.save(key))
  createEffect((was: Message | null) => {
    const now = props.editing
    // Of what was passed on only the note is one's own.
    if (now && now !== was) setEdited(now.forward ? now.forward.note : now.text)
    return now
  }, null)

  const change = (value: string) => {
    setAnswer(null)
    used()
    if (props.editing) {
      setEdited(value)
      return
    }
    write(key, value)
    if (value.trim() && Date.now() - told > 4000) {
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

  const mayBeCommand = () => !props.editing && /^\s*\/[a-z-]*(?:\s|$)/i.test(text())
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
    return !now || (now.is === 'known' && now.complete)
  }
  const unknown = () => {
    const now = line()
    return now?.is === 'none' ? now.why : null
  }

  /* what completes the last word: the field does not say where its caret is */

  const word = () => (props.editing && text().startsWith('/') ? null : wordAt(text(), text().length))
  /** The name of an emoji that is being written. */
  const named = () => {
    const now = word()
    return now?.mark === ':' && now.query.length > 1 ? now.query : null
  }
  createEffect(() => {
    if (named()) void askEmoji()
  })
  const choices = createMemo(() => {
    if (!word()) return []
    const found = choicesFor(
      {
        conversation: props.conversation,
        people: people(),
        conversations: conversations(),
        emoji: emoji(),
        commands: commands(),
        presence: !!status()?.can.people,
      },
      text(),
      text().length,
    )
    const name = named()
    return name
      ? [...found.filter((c) => c.team), ...findEmoji(name).map((e) => emojiChoice(e, name))].slice(0, 8)
      : found
  })
  const choose = (choice: Choice) => {
    const from = word()?.start
    if (from !== undefined) change(text().slice(0, from) + choice.insert)
  }
  const over = () => {
    const now = answer()
    if (now) return now.words
    const [first] = choices()
    return unknown() ?? (first?.command ? `${first.label}  ${first.hint}` : '')
  }

  const mark = async (which: Mark) => {
    if (which !== 'link') {
      change(withMark(text(), which))
      return
    }
    const on = lastWord(text())
    const address = await iii.ui.prompt({
      title: 'Link',
      message: on ? `“${on}” leads there.` : undefined,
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

  const send = async (asText = false) => {
    if (!ready() && !(asText && text().trim() && !busy())) return
    const editing = props.editing
    if (!editing && files().length > 0) {
      // It goes by itself once they are there, with what is written by then.
      setBusy(true)
      const there = await allThere(key)
      setBusy(false)
      if (!there) return
    }
    const words = text().trim()
    const both = !!props.thread && also()
    if (!editing) {
      if (!(await mayTell(words))) return
      if (mayBeCommand() && !asText && readCommand(words)) {
        await run(words)
        return
      }
    }
    const took = editing ? null : takeFiles(key)
    if (took && !words && took.files.length === 0) return
    setBusy(true)
    if (!editing) {
      write(key, '')
      setAlso(false)
    }
    try {
      if (editing) {
        await call('message::edit', { message: editing.id, text: words })
        props.onEdited()
      } else
        await call('message::send', {
          conversation: props.conversation.id,
          thread: props.thread,
          text: words,
          ...(took?.files.length ? { files: took.files } : {}),
          ...(both ? { also: true } : {}),
        })
    } catch (error) {
      iii.ui.toast(say(error), 'error')
      // What the person wrote is not lost, and does not run over what they wrote since.
      if (!editing) {
        took?.back()
        change(text() ? `${words}\n${text()}` : words)
        setAlso(both)
      }
    } finally {
      setBusy(false)
      // The others take a sign that comes right after the message for one about it: the next one goes in 2 s.
      told = Date.now() - 2000
    }
  }

  const sendLater = async (at_: number) => {
    const words = text().trim()
    setSheet(null)
    if (!words || !(await mayTell(words))) return
    await act(async () => {
      await call('schedule::add', { ...at(), text: words, at: at_, ...place() })
      if (textIn(key).trim() === words) write(key, '')
    })
  }
  const pickLater = async () => {
    setSheet(null)
    const moment = await pickTime({
      title: 'Send later',
      subject: text().trim().split('\n')[0],
      button: 'Send later',
      says: 'Goes out {when}.',
      note: NEEDS_A_MACHINE,
      purpose: 'send',
    })
    if (moment) await sendLater(moment.at)
  }

  const add = async () => {
    const entries = [
      ...(canAttach()
        ? [
            {
              label: 'Photos and files',
              icon: 'paperclip' as const,
              run: () => void attach(key, props.conversation.id),
            },
          ]
        : []),
      {
        label: 'Mention somebody',
        icon: 'at-sign' as const,
        run: () => change(`${text()}${/\S$/.test(text()) ? ' ' : ''}@`),
      },
      { label: 'Emoji', icon: 'heart' as const, run: () => setSheet('emoji') },
      { label: 'Formatting', icon: 'type' as const, run: () => setFormatting((on) => !on) },
      // Only words can wait: a file would be gone from here by then.
      ...(text().trim() && !mayBeCommand() && files().length === 0
        ? [{ label: 'Send later…', icon: 'calendar-clock' as const, run: () => setSheet('later') }]
        : []),
    ]
    const which = await iii.ui.actionMenu(null, { actions: entries.map(({ run: _, ...entry }) => entry) })
    entries[which]?.run()
  }

  const waits = () => goesOut(waitsIn(scheduled(), props.conversation.id, props.thread))
  const files = () => (props.editing ? [] : filesIn(key))
  const ready = () =>
    !busy() &&
    (text().trim() !== '' || !!props.editing?.forward || files().length > 0) &&
    !files().some((f) => f.error) &&
    isWhole()
  return (
    <Column gap={8} padding={[8, 12]}>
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
      <Show when={props.editing}>
        <Row gap={8} align="center">
          <Icon name="pencil" size={14} tone="muted" />
          <Text role="small" tone="secondary" weight={1}>
            Editing your message
          </Text>
          <Button testTag="cancel-edit" small kind="ghost" onPress={props.onEdited}>
            Cancel
          </Button>
        </Row>
      </Show>
      <Show when={over()}>
        <Row gap={8} align="center">
          <Text testTag="over" role="small" tone={answer()?.wrong ? 'warning' : 'muted'} weight={1} text={over()} />
          <Show when={!answer() && unknown()}>
            <Button testTag="as-message" small onPress={() => void send(true)}>
              Send as a message
            </Button>
          </Show>
        </Row>
      </Show>
      <Show when={formatting()}>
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
      <Show when={choices().length > 0}>
        <Scroll testTag="choices" axis="horizontal" gap={8}>
          <For each={choices()}>
            {(c) => <Chip testTag={`choice-${c.key}`} text={chip(c)} onPress={() => choose(c)} />}
          </For>
        </Scroll>
      </Show>
      <Show when={files().length > 0}>
        <Scroll testTag="attached" axis="horizontal" gap={8}>
          <Index each={files()}>{(f) => <Waiting of={f()} onOut={() => takeOut(key, f().id)} />}</Index>
        </Scroll>
      </Show>
      <Row gap={8} align="end">
        <Show when={!props.editing}>
          <IconButton testTag="plus" icon="plus" label="Add to the message" size={44} onPress={() => void add()} />
        </Show>
        <TextField
          testTag={props.thread ? 'reply' : 'message'}
          weight={1}
          lines={2}
          placeholder={
            props.thread
              ? 'Reply…'
              : `Message ${props.conversation.kind === 'direct' ? '' : '#'}${props.conversation.title}`
          }
          value={text()}
          onChange={change}
        />
        <Button
          testTag={props.thread ? 'send-reply' : 'send'}
          a11yLabel={props.editing ? 'Save' : 'Send'}
          icon={props.editing ? 'check' : 'arrow-up'}
          kind={ready() ? 'primary' : 'outline'}
          enabled={ready()}
          onPress={() => void send()}
        />
      </Row>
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
