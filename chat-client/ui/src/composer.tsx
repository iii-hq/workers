import { Button, IconButton } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { ArrowUp, Check, CircleAlert, LoaderCircle, Lock, Paperclip, X } from '@iii-workers/icons'
import { type Ref, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { AlsoToChannel } from './also'
import type { Conversation, Message } from './api'
import { Avatar } from './bits'
import { addFile, type Draft, getDraft, sendDraft, setDraft, useDraft } from './drafts'
import { emojiNamed, findEmoji } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { FileGlyph } from './files'
import { Smile } from './icons'
import { Paused } from './paused'
import { useScreen } from './screen'

export interface ComposerHandle {
  focus(): void
  addFiles(files: readonly File[]): void
}

interface Choice {
  key: string
  insert: string
  label: string
  hint: string
  person?: { name: string; display_name: string }
}

/** Opens a message for change in the composer of its conversation or thread. */
export const editMessage = (key: string, message: Message | null) =>
  setDraft(key, (d) => ({ ...d, editing: message && { message, text: message.text } }))

/** Inside a block of code that was begun and not ended, Enter is a new line. */
const inCode = (before: string) => (before.match(/^\s*(?:```|~~~)/gm)?.length ?? 0) % 2 === 1

const WRAPS: Record<string, string> = { b: '**', i: '_', e: '`' }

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
  const { model, status, people, conversations, act, narrow } = useScreen()
  const key = thread ?? conversation.id
  const draft = useDraft(key)
  const { editing } = draft
  const text = editing ? editing.text : draft.text
  const [caret, setCaret] = useState(text.length)
  const [goTo, setGoTo] = useState<{ at: number; end?: number } | null>(null)
  const [chosen, setChosen] = useState(0)
  const [hidden, setHidden] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const field = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)

  const update = (change: (draft: Draft) => Draft) => setDraft(key, change)
  const setText = (next: string) =>
    update((d) => (d.editing ? { ...d, editing: { ...d.editing, text: next } } : { ...d, text: next }))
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
    if (!element) return
    element.style.height = 'auto'
    element.style.height = `${element.scrollHeight}px`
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
  const ready = editing
    ? (editing.text.trim() !== '' || editing.message.forward !== null) && !saving
    : (text.trim() !== '' || draft.files.length > 0) && !broken && !draft.sending

  const send = async () => {
    if (!ready) return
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
    setCaret(0)
    if (sendDraft(model, key, conversation.id, thread)) onSent?.()
  }

  /* people, channels and emoji while they are written */

  const word = /(?:^|[\s(])([@#:])([\p{L}\p{N}_.+-]*)$/u.exec(text.slice(0, caret))
  const typed = word ? word[1] + word[2] : ''
  const start = caret - typed.length
  const choices = useMemo((): Choice[] => {
    if (!word) return []
    const query = word[2].toLowerCase()
    if (word[1] === '@') {
      const inside = new Set(conversation.people.map((p) => p.name))
      const everyone =
        ['channel', 'here', 'everyone', 'all'].some((w) => w.startsWith(query)) && conversation.people.length > 2
      const found = people
        .filter((p) => p.active && !p.me && (conversation.kind !== 'direct' || inside.has(p.name)))
        .filter((p) =>
          [p.name, ...p.display_name.split(/\s+/), p.display_name].some((w) => w.toLowerCase().startsWith(query)),
        )
        .sort((a, b) => Number(inside.has(b.name)) - Number(inside.has(a.name)))
        .slice(0, 7)
        .map((p) => ({
          key: p.name,
          insert: `@${p.name} `,
          label: p.display_name,
          hint: inside.has(p.name) ? `@${p.name}` : `@${p.name}, not in this channel`,
          person: p,
        }))
      return everyone ? [...found, { key: '*', insert: '@channel ', label: 'Everyone here', hint: '@channel' }] : found
    }
    if (word[1] === '#') {
      return conversations
        .filter((c) => c.kind !== 'direct' && !c.archived && c.title.toLowerCase().startsWith(query))
        .slice(0, 7)
        .map((c) => ({ key: c.id, insert: `#${c.title} `, label: `#${c.title}`, hint: c.topic }))
    }
    if (query.length < 2) return []
    return findEmoji(query)
      .slice(0, 7)
      .map((e) => ({ key: e.emoji, insert: `${e.emoji} `, label: `${e.emoji}  ${e.words}`, hint: '' }))
  }, [word?.[1], word?.[2], people, conversations, conversation])
  const open = choices.length > 0 && hidden !== `${start}${typed[0]}`
  const at = Math.min(chosen, choices.length - 1)
  const choose = (choice: Choice) => {
    place(text.slice(0, start) + choice.insert + text.slice(caret), start + choice.insert.length)
    setChosen(0)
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
    <div className="tc-composer">
      <Paused conversation={conversation} />
      {open ? (
        <div className="tc-choices" id={`choices-${key}`} role="listbox">
          {choices.map((choice, i) => (
            <button
              aria-selected={i === at}
              className="tc-choice"
              id={`choice-${key}-${i}`}
              key={choice.key}
              onClick={() => choose(choice)}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => setChosen(i)}
              role="option"
              type="button"
            >
              {choice.person ? <Avatar person={choice.person} size="sm" /> : null}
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
        <textarea
          aria-activedescendant={open ? `choice-${key}-${at}` : undefined}
          aria-autocomplete="list"
          aria-controls={open ? `choices-${key}` : undefined}
          aria-label={placeholder}
          dir="auto"
          enterKeyHint={touch ? 'enter' : 'send'}
          onChange={(e) => {
            const { value, selectionStart: at } = e.target
            const name = /(?:^|[\s(]):([\p{L}\p{N}_+-]{2,}):$/u.exec(value.slice(0, at))?.[1]
            const emoji = name && value.length > text.length ? emojiNamed(name) : undefined
            if (name && emoji) {
              const from = at - name.length - 2
              place(`${value.slice(0, from)}${emoji}${value.slice(at)}`, from + emoji.length)
              return
            }
            setText(value)
            setCaret(at)
            setChosen(0)
            setHidden(null)
            if (!editing && e.target.value.trim()) model.typing(conversation.id, thread)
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
                setHidden(`${start}${typed[0]}`)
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
            } else if (mod && !e.shiftKey && !e.altKey && Object.hasOwn(WRAPS, e.key.toLowerCase())) {
              e.preventDefault()
              e.stopPropagation()
              const mark = WRAPS[e.key.toLowerCase()]
              const next = `${text.slice(0, from)}${mark}${text.slice(from, to)}${mark}${text.slice(to)}`
              place(next, from + mark.length, to + mark.length)
            }
          }}
          onPaste={(e) => {
            const files = [...e.clipboardData.files]
            // An office document puts a picture of its text beside the text.
            if (files.length === 0 || editing || e.clipboardData.getData('text/plain')) return
            e.preventDefault()
            addFiles(files)
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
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
          <span className="tc-composer__hint">
            {secret ? (
              <span title="Only the people in this conversation can read it. The server keeps it encrypted.">
                <Lock size={16} /> Encrypted
              </span>
            ) : null}
            {draft.sending ? (
              <span role="status">Goes out when the files are there</span>
            ) : !touch && !narrow && text.trim() ? (
              <span>
                {inCode(text.slice(0, caret)) ? 'Enter for a new line, the button sends' : 'Shift+Enter for a new line'}
              </span>
            ) : null}
          </span>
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
  )
}
