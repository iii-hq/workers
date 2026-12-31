import { Button, IconButton, useConfirm } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { ArrowUp, CaseSensitive, Check, CircleAlert, LoaderCircle, Lock, Paperclip, X } from '@iii-workers/icons'
import { type Ref, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { AlsoToChannel } from './also'
import type { Conversation, Message, Ran } from './api'
import { Avatar, useGoes } from './bits'
import { beginsCommand, commandLine, readCommand } from './commands'
import { asksBefore, type Choice, choicesFor, wordAt } from './complete'
import { leave } from './conversation-actions'
import { Custom, useTeamEmoji } from './custom'
import {
  addFile,
  type Draft,
  getDraft,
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
import { FileGlyph } from './files'
import { format, type Mark, markOfKey, marksAt, newLine, unmarked, type Written, withoutEmpty } from './format'
import { FormatRow, useFormatting } from './format-row'
import { Smile } from './icons'
import { Paused } from './paused'
import { say } from './say'
import { useScreen } from './screen'
import { GoesOut, SendLater } from './send-later'
import { useCommands } from './use-commands'
import { uuid } from './uuid'

export interface ComposerHandle {
  focus(): void
  addFiles(files: readonly File[]): void
}

/** Opens a message for change in the composer of its conversation or thread. */
export const editMessage = (key: string, message: Message | null) =>
  setDraft(key, (d) => ({ ...d, editing: message && { message, text: message.text } }))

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
  const field = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)

  const update = (change: (draft: Draft) => Draft) => setDraft(key, change)
  const setText = (next: string) => {
    setAnswer(null)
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
  }, [text])

  const addFiles = (files: readonly File[]) => {
    for (const file of files) {
      const refused =
        file.size > status.max_file_bytes
          ? `Larger than ${formatBytes(status.max_file_bytes)}`
          : file.size === 0
            ? 'This is empty, or a folder'
            : null
      addFile(model, key, conversation.id, thread, file, refused)
    }
    field.current?.focus()
  }

  useImperativeHandle(ref, () => ({ focus: () => field.current?.focus(), addFiles }))

  const broken = !editing && draft.files.some((f) => f.error)
  const length = lengthOf(text)
  const tooLong = length > MAX_TEXT
  const mayBeCommand = !editing && beginsCommand(text)
  const commands = useCommands(model, conversation.id, mayBeCommand)
  // Before the list is here, the worker says what a line is.
  const line = mayBeCommand && commands ? commandLine(text, commands) : null
  const whole = !line || line.is === 'known'
  const ready = tooLong
    ? false
    : editing
      ? (editing.text.trim() !== '' || editing.message.forward !== null) && !saving
      : (text.trim() !== '' || draft.files.length > 0) && !broken && !draft.sending && !saving && whole

  /** Whoever tells many people at once is asked before. */
  const mayTell = async () => {
    const asks = asksBefore(text, conversation, people, status.can.people)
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
      if (text.trim() !== message.text.trim()) {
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

  const secret = conversation.kind !== 'open'
  const where = conversation.kind === 'direct' ? conversation.title : `#${conversation.title}`
  const placeholder = thread
    ? 'Reply…'
    : conversation.kind === 'direct' && conversation.people.length === 1
      ? 'Write a note to yourself'
      : `Message ${where}`
  // A finger's Enter is a new line, as in every other app; the button sends.
  const touch = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches

  return (
    <>
      {dialog}
      <Paused conversation={conversation} />
      {editing ? null : <GoesOut conversation={conversation.id} thread={thread} />}
      {tooLong ? (
        <p className="tc-line" role="status">
          <CircleAlert size={16} />
          <span>
            {length.toLocaleString()} characters. A message has up to {MAX_TEXT.toLocaleString()}.
          </span>
          {editing ? null : (
            <button className="tc-link" disabled={saving} onClick={() => void sendFile()} type="button">
              {saving ? 'Sending…' : 'Send as a file'}
            </button>
          )}
        </p>
      ) : answer || line?.is === 'none' ? (
        <p className="tc-line" role="status">
          {answer && !answer.wrong ? <Check size={16} /> : <CircleAlert size={16} />}
          <span>{answer?.words ?? (line?.is === 'none' ? line.why : '')}</span>
          {!answer || line?.is === 'none' ? (
            <button className="tc-link" onClick={() => void send(true)} type="button">
              Send as a message
            </button>
          ) : null}
        </p>
      ) : null}
      <div className="tc-composer">
        {open ? (
          <div className="tc-choices" id={`choices-${key}`} role="listbox">
            {choices.map((choice, i) => (
              <button
                aria-selected={i === at}
                className="tc-choice"
                data-wide={choice.command ? '' : undefined}
                id={`choice-${key}-${i}`}
                key={choice.key}
                onClick={() => choose(choice)}
                onMouseDown={(e) => e.preventDefault()}
                onMouseEnter={() => setChosen(i)}
                role="option"
                type="button"
              >
                {choice.person ? <Avatar person={choice.person} size="sm" /> : null}
                {choice.team ? <Custom emoji={choice.team} /> : null}
                {choice.emoji ? <span className="tc-choice__glyph">{choice.emoji}</span> : null}
                <span className="tc-choice__label">{choice.label}</span>
                <span className="tc-choice__hint">{choice.hint}</span>
              </button>
            ))}
          </div>
        ) : null}
        <form
          className="tc-composer__box"
          data-editing={editing ? '' : undefined}
          onSubmit={(e) => {
            e.preventDefault()
            void send()
          }}
        >
          {editing ? (
            <div className="tc-composer__mode">
              <span>Editing your message</span>
              <Button onClick={() => edit(null)} size="sm" type="button" variant="secondary">
                Cancel
              </Button>
            </div>
          ) : null}
          {!editing && draft.files.length > 0 ? (
            <ul className="tc-uploads">
              {draft.files.map((f) => (
                <li className="tc-upload" data-error={f.error ? '' : undefined} key={f.key}>
                  {f.error ? (
                    <CircleAlert size={16} />
                  ) : f.preview ? (
                    <img alt="" className="tc-upload__picture" src={f.preview} />
                  ) : f.added ? (
                    <FileGlyph file={f} />
                  ) : (
                    <LoaderCircle className="iii-ui-spin" size={16} />
                  )}
                  <span className="tc-upload__name" title={f.name}>
                    {f.name}
                  </span>
                  <span className="tc-upload__state">
                    {f.error ?? (f.added ? formatBytes(f.size) : `${Math.round(f.progress * 100)}%`)}
                  </span>
                  <IconButton
                    label={`Take ${f.name} out`}
                    onClick={() => {
                      update((d) => ({ ...d, files: d.files.filter((x) => x.key !== f.key), sending: false }))
                      field.current?.focus()
                    }}
                    size="xs"
                    type="button"
                  >
                    <X size={16} />
                  </IconButton>
                </li>
              ))}
            </ul>
          ) : null}
          {broken ? (
            <p className="tc-composer__why" role="status">
              {draft.files.length > 1 || text.trim()
                ? 'Take out what is marked, and the rest can go.'
                : 'This cannot go.'}
            </p>
          ) : null}
          {formatting ? <FormatRow on={marks} onPress={mark} /> : null}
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
              const mod = e.metaKey || e.ctrlKey
              const { selectionStart: from, selectionEnd: to } = e.currentTarget
              if (e.key === 'Enter' && !e.shiftKey && !e.altKey && (mod || (!touch && !inCode(text.slice(0, from))))) {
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
            onSelect={(e) => setCaret(e.currentTarget.selectionStart, e.currentTarget.selectionEnd)}
            placeholder={placeholder}
            ref={field}
            rows={1}
            value={text}
          />
          {thread && !editing ? <AlsoToChannel conversation={conversation} thread={thread} /> : null}
          <div className="tc-composer__bar">
            {editing ? null : (
              <>
                <input
                  hidden
                  multiple
                  onChange={(e) => {
                    addFiles([...(e.target.files ?? [])])
                    e.target.value = ''
                  }}
                  ref={picker}
                  type="file"
                />
                <IconButton label="Attach files" onClick={() => picker.current?.click()} size="sm" type="button">
                  <Paperclip size={16} />
                </IconButton>
              </>
            )}
            <EmojiPicker
              align="start"
              onPick={(emoji) => place(text.slice(0, caret) + emoji + text.slice(caret), caret + emoji.length)}
              trigger={
                <button aria-label="Emoji" className="tc-tool" title="Emoji" type="button">
                  <Smile size={16} />
                </button>
              }
            />
            <button
              aria-label="Formatting"
              aria-pressed={formatting}
              className="tc-tool"
              onClick={toggleFormatting}
              onMouseDown={(e) => e.preventDefault()}
              title="Formatting"
              type="button"
            >
              <CaseSensitive size={16} />
            </button>
            <span className="tc-composer__hint">
              {secret ? (
                <span title="Only the people in this conversation can read it. The server keeps it encrypted.">
                  <Lock size={16} /> Encrypted
                </span>
              ) : null}
              {draft.sending ? (
                <span role="status">Goes out when the files are there</span>
              ) : !touch && !narrow && text.trim() && !mayBeCommand ? (
                <span>
                  {inCode(text.slice(0, caret))
                    ? 'Enter for a new line, the button sends'
                    : 'Shift+Enter for a new line'}
                </span>
              ) : null}
            </span>
            {!editing && ready && !mayBeCommand && draft.files.length === 0 ? <SendLater onChoose={sendLater} /> : null}
            <Button
              aria-label={editing ? 'Save' : 'Send'}
              disabled={!ready}
              size="icon"
              title={editing ? 'Save' : 'Send'}
              type="submit"
              variant={ready ? 'primary' : 'secondary'}
            >
              {editing ? <Check size={16} /> : <ArrowUp size={16} />}
            </Button>
          </div>
        </form>
      </div>
    </>
  )
}
