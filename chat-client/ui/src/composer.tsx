import { Button, useConfirm } from '@iii-dev/console-ui'
import { ArrowUp, AtSign, CaseSensitive, Check, CircleAlert } from '@iii-workers/icons'
import { type Ref, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { AddMenu } from './add'
import { FromAgents, intoField } from './agents'
import { AlsoToChannel } from './also'
import type { Conversation, FileInfo, Message, Ran, Thing, ThingItem, ThingKind } from './api'
import { type Asking, ready as askable, asked, choicesIn, leftOver } from './ask'
import { AskingCard, Making, Offer } from './asking'
import { useGoes } from './bits'
import { beginsCommand, commandLine, readCommand, saidIn } from './commands'
import { asksBefore, type Choice, choicesFor, wordAt } from './complete'
import { Choices, Tray, Uploads, Words } from './composer-parts'
import { leave } from './conversation-actions'
import { useTeamEmoji } from './custom'
import {
  addAdded,
  addFile,
  addThing,
  type Draft,
  getDraft,
  goesAlong,
  lengthOf,
  MAX_TEXT,
  placeDraft,
  saveDraft,
  sendAsFile,
  sendDraft,
  setDraft,
  useDraft,
} from './drafts'
import { emojiNamed, withEmoji } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { useEmoji } from './every-emoji'
import { format, type Mark, markOfKey, marksAt, newLine, unmarked, type Written, withoutEmpty } from './format'
import { FormatRow, useFormatting } from './format-row'
import { Smile } from './icons'
import { lookOf } from './look'
import { hasMore } from './message-actions'
import { Away, Paused } from './paused'
import { useTalk } from './recorder'
import { MicrophoneButton, RecordingField, TalkLine } from './recording'
import { useNames } from './rich'
import { say } from './say'
import { useScreen } from './screen'
import { GoesOut, SendLater } from './send-later'
import { shortNames } from './short'
import { sizeOf } from './size'
import { FieldThings } from './things'
import { useCommands } from './use-commands'
import { uuid } from './uuid'

export interface ComposerHandle {
  focus(): void
  addFiles(files: readonly File[]): void
}

/** Opens a message for change in the composer of its conversation or thread. */
export const editMessage = (key: string, message: Message | null) =>
  setDraft(key, (d) => ({ ...d, editing: message && { message, text: message.said } }))

/** How long a question is made, for who sees it. */
const MAKING = 1_500

/** Inside a block of code that was begun and not ended, Enter is a new line. */
const inCode = (before: string) => (before.match(/^\s*(?:```|~~~)/gm)?.length ?? 0) % 2 === 1

export function Composer({
  conversation,
  thread,
  lastOwn,
  onSent,
  ref,
}: {
  conversation: Conversation
  thread?: string
  /** The arrow up in an empty field changes this one. */
  lastOwn: () => Message | undefined
  onSent?: () => void
  ref?: Ref<ComposerHandle>
}) {
  const screen = useScreen()
  const { model, status, people, conversations, act, narrow } = screen
  const emoji = useTeamEmoji()
  const { confirm, dialog } = useConfirm()
  const key = thread ?? conversation.id
  const draft = useDraft(key)
  const { recorder } = model
  const talk = useTalk(recorder, key)
  const { take } = talk
  const { editing } = draft
  const text = editing ? editing.text : draft.text
  const [selected, setSelected] = useState({ from: text.length, to: text.length })
  const caret = Math.min(selected.from, text.length)
  const setCaret = (from: number, to = from) => setSelected({ from, to })
  /** What came of a command stands over the field for a while, and why it was not done until something is written. */
  const [answer, setAnswer] = useState<{ words: string; wrong: boolean } | null>(null)
  useGoes(answer && !answer.wrong ? answer : null, () => setAnswer(null))
  const [formatting, toggleFormatting] = useFormatting()
  const [goTo, setGoTo] = useState<{ at: number; end?: number } | null>(null)
  const [chosen, setChosen] = useState(0)
  const [hidden, setHidden] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  /** The choices that the person does not want to be asked about, as they are written. */
  const [refused, setRefused] = useState<string | null>(null)
  const [making, setMaking] = useState(false)
  const field = useRef<HTMLTextAreaElement>(null)
  const words = useRef<HTMLDivElement>(null)
  const names = useNames()
  const look = useMemo(() => lookOf(text, names), [text, names])

  const update = (change: (draft: Draft) => Draft) => setDraft(key, change)
  const setText = (next: string) => {
    setAnswer(null)
    // Another message: what was not wanted for the last one may be for this.
    if (!next) setRefused(null)
    update((d) => (d.editing ? { ...d, editing: { ...d.editing, text: next } } : { ...d, text: next }))
  }
  const edit = (message: Message | null) => editMessage(key, message)

  const place = (next: string, at: number, end?: number) => {
    setText(next)
    setCaret(end ?? at)
    setGoTo({ at, end })
  }
  // Before the next key is read: a caret that is put back later moves under the fingers of who types on.
  useLayoutEffect(() => {
    if (!goTo) return
    field.current?.focus()
    field.current?.setSelectionRange(goTo.at, goTo.end ?? goTo.at)
  }, [goTo])

  // What was begun goes to the person's other machines when they pause, or leave.
  useLayoutEffect(() => {
    placeDraft(key, conversation.id, thread)
    return () => void saveDraft(key)
  }, [key, conversation.id, thread])

  // Whoever comes back to a draft, or opens a message for change, goes on at its end.
  const editingId = editing?.message.id
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when another text is in the field, not while it changes
  useLayoutEffect(() => {
    const end = text.length
    setCaret(end)
    if (editingId) setGoTo({ at: end })
    else field.current?.setSelectionRange(end, end)
  }, [editingId, key])

  const spoke = useRef(false)
  const speaks = take !== null
  useEffect(() => {
    // The field is there again. With a finger that would bring up the keyboard.
    if (spoke.current && !speaks && !matchMedia('(pointer: coarse)').matches) field.current?.focus()
    spoke.current = speaks
  }, [speaks])
  // As tall as what is in it; the stylesheet says where it stops.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the text decides the height
  useLayoutEffect(() => {
    const element = field.current
    const box = element?.form
    if (!element || !box) return
    // The box keeps its height while the text is measured: else the list over it grows for a moment, and loses its end.
    box.style.minHeight = `${box.offsetHeight}px`
    element.style.height = 'auto'
    element.style.height = `${element.scrollHeight}px`
    box.style.minHeight = ''
    if (words.current) words.current.scrollTop = element.scrollTop
  }, [text, speaks])

  // Nobody is heard in a conversation that is not on screen.
  useEffect(() => () => recorder.leave(key), [recorder, key])
  const useIt = async () => {
    const used = await recorder.use(key)
    if (!used) return
    if ('voice' in used) {
      model.send({ conversation: conversation.id, thread: thread ?? null, text: '', files: [], voice: used.voice })
      onSent?.()
      return
    }
    // Where the person was writing, as if they had typed it.
    const { text: now } = getDraft(key)
    const at = Math.min(caret, now.length)
    const [before, after] = [now.slice(0, at), now.slice(at)]
    const put = `${/\S$/.test(before) ? ' ' : ''}${used.text}${/^\S/.test(after) ? ' ' : ''}`
    place(before + put + after, at + put.length)
  }

  const addFiles = (files: readonly File[]) => {
    for (const file of files) {
      const refused =
        file.size > status.max_file_bytes
          ? `A file has at most ${sizeOf(status.max_file_bytes)}`
          : file.size === 0
            ? 'This is empty, or a folder'
            : null
      addFile(model, key, conversation.id, thread, file, refused)
    }
    field.current?.focus()
  }

  useImperativeHandle(ref, () => ({ focus: () => field.current?.focus(), addFiles }))

  const broken = !editing && draft.files.some((f) => f.error)
  const stuck =
    draft.files.length > 1 || text.trim() ? 'Take out what is marked, and the rest can go' : 'This file cannot go'
  const { ask } = draft
  // With a question or a card it is a message, whatever it begins with.
  const mayBeCommand = !editing && !ask && draft.things.length === 0 && beginsCommand(text)
  const length = lengthOf(mayBeCommand ? saidIn(text) : text)
  const tooLong = length > MAX_TEXT
  const left = MAX_TEXT - length
  const commands = useCommands(model, conversation.id, mayBeCommand)
  // Before the list is here, the worker says what a line is.
  const line = mayBeCommand && commands ? commandLine(text, commands) : null
  const whole = !line || line.is === 'known'
  const ready = tooLong
    ? false
    : editing
      ? (editing.text.trim() !== '' || hasMore(editing.message)) && !saving
      : (text.trim() !== '' || goesAlong(draft)) &&
        !broken &&
        !draft.sending &&
        !saving &&
        whole &&
        (!ask || (askable(ask) && !making))

  /** Whoever tells many people at once is asked before. */
  const mayTell = async (words = text) => {
    const asks = asksBefore(words, conversation, people, status.can.people)
    return !asks || confirm({ title: asks.title, description: asks.words, confirmLabel: 'Send' })
  }

  const run = async () => {
    setSaving(true)
    setAnswer(null)
    try {
      const ran = await model.call<Ran>('command::run', {
        conversation: conversation.id,
        ...(thread ? { thread } : {}),
        // Typed, it is an emoji already; pasted it is still its name.
        text: withEmoji(text.trim(), emoji, known),
        ...model.clock,
        id: uuid(),
      })
      if (ran.leave) {
        await leave({ conversation, screen, confirm, left: () => screen.show(null) })
      }
      // What was written since stays.
      if (getDraft(key).text === text) place('', 0)
      if (ran.say) setAnswer({ words: ran.say, wrong: false })
      if (ran.open) screen.openConversation(ran.open)
      else if (ran.message) onSent?.()
    } catch (error) {
      setAnswer({ words: say(error), wrong: true })
    } finally {
      setSaving(false)
    }
  }

  const sendLater = async (at: number) => {
    if (!(await mayTell())) return
    const waits = { conversation: conversation.id, ...(thread ? { thread } : {}), text: text.trim(), at }
    await model.call('schedule::add', { ...waits, ...model.clock })
    if (getDraft(key).text === text) place('', 0)
  }

  const sendFile = async () => {
    setSaving(true)
    await act(async () => {
      if (await sendAsFile(model, key, conversation.id, thread)) onSent?.()
    })
    setSaving(false)
    field.current?.focus()
  }

  const send = async (asText = false) => {
    if (!ready && (!asText || tooLong)) return
    if (editing) {
      const { message, text } = editing
      if (text.trim() !== message.said.trim()) {
        setSaving(true)
        const saved = await act(() => model.call('message::edit', { message: message.id, text: text.trim() }))
        setSaving(false)
        if (!saved) return
      }
      // Another message may be open by now.
      if (getDraft(key).editing?.message.id === message.id) edit(null)
      return
    }
    if (mayBeCommand && !asText && readCommand(text)) {
      if (await mayTell()) await run()
      return
    }
    if (!(await mayTell())) return
    // Pressed, and then nothing was written: the marks are not what was meant.
    const said = withoutEmpty({ text, from: caret, to: Math.min(selected.to, text.length) })
    if (said !== text && getDraft(key).text === text) setText(said)
    setCaret(0)
    if (sendDraft(model, key, conversation.id, thread)) onSent?.()
  }

  /* people, channels, emoji and commands while they are written */

  const word = editing && text.startsWith('/') ? null : wordAt(text, caret)
  const known = useEmoji(model, word?.mark === ':')
  const choices = useMemo(
    () =>
      choicesFor(
        { conversation, people, conversations, emoji, known, commands, presence: status.can.people },
        word ? text : '',
        caret,
      ),
    [conversation, people, conversations, emoji, known, commands, status.can.people, word === null, text, caret],
  )
  const open = !!word && choices.length > 0 && hidden !== `${word.start}${word.mark}`
  const at = Math.min(chosen, choices.length - 1)
  const choose = (choice: Choice) => {
    if (!word) return
    place(text.slice(0, word.start) + choice.insert + text.slice(caret), word.start + choice.insert.length)
    setChosen(0)
  }

  /** A command that was only begun cannot go: Send does what Enter does then, and takes the marked one. */
  const chooses = open && mayBeCommand && !whole

  const offered =
    open && word ? (
      <Choices at={at} choices={choices} id={key} mark={word.mark} onAt={setChosen} onChoose={choose} />
    ) : null

  /* a question of what is written, that is answered by pressing */

  const called = useMemo(
    () => people.flatMap((p) => [p.name, p.display_name, shortNames(people).get(p.name) ?? p.display_name]),
    [people],
  )
  const choice = useMemo(
    () => (editing || ask || mayBeCommand ? null : choicesIn(text, called)),
    [editing, ask, mayBeCommand, text, called],
  )
  const offers = choice && !open && refused !== choice.options.join('\n') ? choice : null
  const make = (asking: Asking) => {
    const left = leftOver(text, called, asking)
    update((d) => ({ ...d, ask: asking, askOf: { text: d.text, left } }))
    place(left ? `${left} ` : '', left ? left.length + 1 : 0)
    // Without motion there is nothing to wait for.
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return
    setMaking(true)
  }
  useEffect(() => {
    if (!making) return
    const timer = setTimeout(() => setMaking(false), MAKING)
    return () => clearTimeout(timer)
  }, [making])
  /** Of what was written in the menu, else of what is in the field. */
  const askFor = (words: string) => {
    if (!words.trim() && text.trim()) return make(asked(text, called))
    const asking = asked(words, called)
    update((d) => ({ ...d, ask: asking, askOf: null }))
    if (asking.question && !matchMedia('(prefers-reduced-motion: reduce)').matches) setMaking(true)
  }
  /** Something of another worker: a file of it is a file like any other, all else a card. */
  const takeAlong = async (kind: ThingKind['kind'], { id }: ThingItem) => {
    if (kind === 'file') {
      addAdded(key, await model.call<FileInfo>('thing::file', { conversation: conversation.id, id }))
      return
    }
    addThing(key, await model.call<Thing>('thing::get', { kind, id }))
  }
  const changeAsk = (change: (asking: Asking) => Asking) => update((d) => (d.ask ? { ...d, ask: change(d.ask) } : d))
  /** The words it was made of come back, unless others were written since. */
  const dropAsk = () => {
    const { askOf } = getDraft(key)
    update((d) => ({ ...d, ask: null, askOf: null }))
    if (!askOf || text.trim() !== askOf.left) return field.current?.focus()
    setRefused(choicesIn(askOf.text, called)?.options.join('\n') ?? null)
    place(askOf.text, askOf.text.length)
  }

  const mention = () => {
    const before = text.slice(0, caret)
    const put = /[^\s(]$/.test(before) ? ' @' : '@'
    place(before + put + text.slice(caret), caret + put.length)
    setHidden(null)
  }

  /* marks around what is written */

  const marks = useMemo(
    () => (formatting ? marksAt({ text, from: caret, to: Math.min(selected.to, text.length) }) : new Set<Mark>()),
    [formatting, text, caret, selected.to],
  )
  /** Changes the field as if it was typed, so that the browser's Undo takes it back. */
  const write = (next: Written) => {
    const element = field.current
    if (!element) return
    const goOn = () => {
      setCaret(next.from, next.to)
      setGoTo({ at: next.from, end: next.to })
    }
    // Only the caret moved, out of a mark: `delete` would take the letter before it.
    if (next.text === text) return goOn()
    let from = 0
    while (from < text.length && from < next.text.length && text[from] === next.text[from]) from++
    let end = 0
    const most = Math.min(text.length, next.text.length) - from
    while (end < most && text[text.length - 1 - end] === next.text[next.text.length - 1 - end]) end++
    const put = next.text.slice(from, next.text.length - end)
    element.focus()
    element.setSelectionRange(from, text.length - end)
    const typed = put ? document.execCommand('insertText', false, put) : document.execCommand('delete')
    if (!typed || element.value !== next.text) setText(next.text)
    goOn()
  }
  const mark = (which: Mark) => {
    const { selectionStart: from, selectionEnd: to } = field.current ?? { selectionStart: caret, selectionEnd: caret }
    write(format({ text, from, to }, which))
  }

  const where = conversation.kind === 'direct' ? conversation.title : `#${conversation.title}`
  const placeholder = ask
    ? 'Say something with it'
    : thread
      ? 'Reply in the thread'
      : conversation.kind === 'direct' && conversation.people.length === 1
        ? 'Write a note to yourself'
        : `Message ${where}`
  // A finger's Enter is a new line, as in every other app; the button sends.
  const touch = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches

  return (
    <>
      {dialog}
      <Away conversation={conversation} thread={thread} />
      <Paused conversation={conversation} />
      {editing ? null : <GoesOut conversation={conversation.id} thread={thread} />}
      {editing ? null : (
        <FromAgents
          conversation={conversation}
          mayTell={mayTell}
          onChange={(words) => {
            intoField(key, words)
            const { length } = getDraft(key).text
            setCaret(length)
            setGoTo({ at: length })
          }}
          onSent={() => onSent?.()}
          thread={thread}
        />
      )}
      {tooLong ? (
        <p className="tc-line" data-warn role="status">
          <CircleAlert size={16} />
          <span>
            {length.toLocaleString()} characters. A message has up to {MAX_TEXT.toLocaleString()}.
          </span>
          {editing ? null : (
            <button className="tc-line__act" disabled={saving} onClick={() => void sendFile()} type="button">
              {saving ? 'Sending…' : 'Send as a file'}
            </button>
          )}
        </p>
      ) : answer || line?.is === 'none' ? (
        <p className="tc-line" data-warn={answer && !answer.wrong ? undefined : ''} role="status">
          {answer && !answer.wrong ? <Check size={16} /> : <CircleAlert size={16} />}
          <span>{answer?.words ?? (line?.is === 'none' ? line.why : '')}</span>
          {!answer || line?.is === 'none' ? (
            <button className="tc-line__act" onClick={() => void send(true)} type="button">
              Send as a message
            </button>
          ) : null}
        </p>
      ) : null}
      <TalkLine place={key} recorder={recorder} talk={talk} />
      {/* On a phone it stands over the field and what is behind it, and the messages make room. */}
      {narrow ? offered : null}
      <div className="tc-composer">
        {editing ? null : <Tray conversation={conversation} />}
        <form
          className="tc-composer__box"
          data-editing={editing ? '' : undefined}
          onSubmit={(e) => {
            e.preventDefault()
            if (take) return
            if (chooses) choose(choices[at])
            else void send()
          }}
        >
          {take ? (
            <RecordingField
              narrow={narrow || !!thread}
              onUse={() => void useIt()}
              place={key}
              recorder={recorder}
              take={take}
            />
          ) : (
            <>
              {narrow ? null : offered}
              {editing ? (
                <div className="tc-composer__mode">
                  <span>Editing your message</span>
                  <Button onClick={() => edit(null)} size="sm" type="button" variant="secondary">
                    Cancel
                  </Button>
                </div>
              ) : null}
              {ask && !editing ? (
                making ? (
                  <Making asking={ask} />
                ) : (
                  <AskingCard
                    asking={ask}
                    onChange={changeAsk}
                    onDone={() => field.current?.focus()}
                    onDrop={dropAsk}
                    short={narrow || !!thread}
                  />
                )
              ) : null}
              <div className="tc-words" data-look={look ? '' : undefined}>
                {look ? <Words look={look} ref={words} /> : null}
                <textarea
                  aria-activedescendant={open ? `choice-${key}-${at}` : undefined}
                  aria-autocomplete="list"
                  aria-controls={open ? `choices-${key}` : undefined}
                  aria-label={placeholder}
                  dir="auto"
                  enterKeyHint={touch ? 'enter' : 'send'}
                  onChange={(e) => {
                    const { value, selectionStart: at } = e.target
                    const name = /(?:^|[\s(]):([\p{L}\p{N}_+-]+):$/u.exec(value.slice(0, at))?.[1]
                    const ours = emoji.some((e) => e.name === name)
                    const letter = name && !ours && value.length > text.length ? emojiNamed(name, known) : undefined
                    if (name && letter) {
                      const from = at - name.length - 2
                      place(`${value.slice(0, from)}${letter}${value.slice(at)}`, from + letter.length)
                      return
                    }
                    setText(value)
                    setCaret(at)
                    setChosen(0)
                    setHidden(null)
                    if (!editing && value.trim() && !beginsCommand(value)) model.typing(conversation.id, thread)
                  }}
                  onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing) return
                    if (open) {
                      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                        e.preventDefault()
                        setChosen((at + (e.key === 'ArrowDown' ? 1 : choices.length - 1)) % choices.length)
                        return
                      }
                      if (e.key === 'Enter' || e.key === 'Tab') {
                        e.preventDefault()
                        choose(choices[at])
                        return
                      }
                      if (e.key === 'Escape') {
                        e.preventDefault()
                        e.stopPropagation()
                        setHidden(word && `${word.start}${word.mark}`)
                        return
                      }
                    }
                    if (offers && !e.shiftKey && (e.key === 'Tab' || e.key === 'Escape')) {
                      e.preventDefault()
                      e.stopPropagation()
                      if (e.key === 'Tab') make(offers)
                      // From here on Tab leaves the field again.
                      else setRefused(offers.options.join('\n'))
                      return
                    }
                    const mod = e.metaKey || e.ctrlKey
                    const { selectionStart: from, selectionEnd: to } = e.currentTarget
                    if (
                      e.key === 'Enter' &&
                      !e.shiftKey &&
                      !e.altKey &&
                      (mod || (!touch && !inCode(text.slice(0, from))))
                    ) {
                      e.preventDefault()
                      void send()
                    } else if (e.key === 'Escape' && editing) {
                      e.preventDefault()
                      e.stopPropagation()
                      edit(null)
                    } else if (e.key === 'ArrowUp' && !e.altKey && !text && !editing) {
                      const own = lastOwn()
                      if (own) {
                        e.preventDefault()
                        edit(own)
                      }
                    } else if (e.key === 'Enter' && !mod && !e.altKey) {
                      const next = newLine({ text, from, to })
                      if (!next) return
                      e.preventDefault()
                      write(next)
                    } else if (e.key === 'Backspace' && !mod && !e.altKey) {
                      const bare = unmarked({ text, from, to })
                      if (!bare) return
                      e.preventDefault()
                      write(bare)
                    } else if (mod && !e.altKey) {
                      const which = markOfKey(e)
                      if (!which) return
                      e.preventDefault()
                      e.stopPropagation()
                      mark(which)
                    }
                  }}
                  onPaste={(e) => {
                    const files = [...e.clipboardData.files]
                    // An office document puts a picture of its text beside the text.
                    if (files.length === 0 || editing || e.clipboardData.getData('text/plain')) return
                    e.preventDefault()
                    addFiles(files)
                  }}
                  onScroll={(e) => {
                    if (words.current) words.current.scrollTop = e.currentTarget.scrollTop
                  }}
                  onSelect={(e) => setCaret(e.currentTarget.selectionStart, e.currentTarget.selectionEnd)}
                  placeholder={placeholder}
                  ref={field}
                  rows={1}
                  value={text}
                />
              </div>
              {editing ? null : (
                <FieldThings
                  onOut={(gone) => {
                    update((d) => ({ ...d, things: d.things.filter((t) => t !== gone) }))
                    field.current?.focus()
                  }}
                  small={!!ask || !!thread}
                  things={draft.things}
                />
              )}
              {!editing && draft.files.length > 0 ? (
                <Uploads
                  files={draft.files}
                  onOut={(gone) => {
                    update((d) => ({ ...d, files: d.files.filter((f) => f.key !== gone), sending: false }))
                    field.current?.focus()
                  }}
                />
              ) : null}
              {offers ? <Offer asking={offers} keys={!touch} onMake={() => make(offers)} /> : null}
              <p className="tc-unseen" role="status">
                {offers && !touch ? 'Tab makes it something they can press, Escape goes on writing' : null}
              </p>
              {/* It is red in the row of files; who can not see that is told, and Send says it, too. */}
              <p className="tc-unseen" role="status">
                {broken ? stuck : null}
              </p>
              {formatting ? <FormatRow on={marks} onPress={mark} /> : null}
              {/* A choice about what is written: it comes with the first words. */}
              {thread && !editing && (text || goesAlong(draft) || draft.also) ? (
                <AlsoToChannel conversation={conversation} thread={thread} />
              ) : null}
              <div className="tc-composer__bar">
                {editing ? null : (
                  <AddMenu
                    back={field}
                    onAsk={ask ? null : askFor}
                    onFiles={addFiles}
                    onThing={takeAlong}
                    taken={draft.things.length}
                  />
                )}
                <button
                  aria-label="Formatting"
                  aria-pressed={formatting}
                  className="tc-tool"
                  onClick={toggleFormatting}
                  onMouseDown={(e) => e.preventDefault()}
                  title="Formatting"
                  type="button"
                >
                  <CaseSensitive size={20} />
                </button>
                <EmojiPicker
                  align="start"
                  onPick={(emoji) => place(text.slice(0, caret) + emoji + text.slice(caret), caret + emoji.length)}
                  trigger={
                    <button aria-label="Emoji" className="tc-tool" title="Emoji" type="button">
                      <Smile size={18} />
                    </button>
                  }
                />
                {narrow ? null : (
                  // On a phone there is no room for it, and its keyboard has an `@`.
                  <button
                    aria-label="Mention somebody"
                    className="tc-tool"
                    onClick={mention}
                    title="Mention"
                    type="button"
                  >
                    <AtSign size={18} />
                  </button>
                )}
                {status.can.voice && !editing ? (
                  <MicrophoneButton onPress={() => recorder.start(key, conversation.id)} />
                ) : null}
                <span className="tc-composer__hint">
                  {draft.sending ? (
                    <span role="status">Goes out when the files are there</span>
                  ) : left < MAX_TEXT / 5 ? (
                    <span data-over={tooLong || undefined} title={`Of ${MAX_TEXT.toLocaleString()} characters`}>
                      {left.toLocaleString()} left
                    </span>
                  ) : !touch && !narrow && inCode(text.slice(0, caret)) ? (
                    <span>Enter for a new line, the button sends</span>
                  ) : null}
                </span>
                {editing ? null : (
                  <SendLater enabled={ready && !mayBeCommand && !goesAlong(draft)} onChoose={sendLater} />
                )}
                <button
                  aria-label={editing ? 'Save' : 'Send'}
                  className="tc-tool tc-tool--send"
                  // It can be pressed while files are on their way: the message goes once they are there.
                  data-waits={!editing && draft.files.some((f) => !f.added) ? '' : undefined}
                  disabled={!ready && !chooses}
                  title={editing ? 'Save' : broken ? stuck : 'Send'}
                  type="submit"
                >
                  {editing ? <Check size={18} /> : <ArrowUp size={18} />}
                </button>
              </div>
            </>
          )}
        </form>
      </div>
    </>
  )
}
