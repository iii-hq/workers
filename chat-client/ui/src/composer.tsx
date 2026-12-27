import { Button, IconButton } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { ArrowUp, Check, CircleAlert, LoaderCircle, Lock, Paperclip, X } from '@iii-workers/icons'
import { type Ref, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Conversation, FileInfo, Message } from './api'
import { Avatar } from './bits'
import { findEmoji } from './emoji'
import { EmojiPicker } from './emoji-picker'
import { FileGlyph } from './files'
import { Smile } from './icons'
import { say } from './say'
import { useScreen } from './screen'
import { upload } from './transfer'

interface Pending {
  key: string
  file: File
  progress: number
  added: FileInfo | null
  error: string | null
  stop: AbortController
}

interface Draft {
  text: string
  files: Pending[]
}

/** What was begun and not sent, by conversation or thread: it is there when the person comes back to it. */
const drafts = new Map<string, Draft>()
/** A word is worth keeping over a reload, but not on a computer that is not theirs once the tab is closed. */
const stored = (key: string) => `chat-client:draft:${key}`

function readDraft(key: string): Draft {
  const known = drafts.get(key)
  if (known) return known
  try {
    return { text: sessionStorage.getItem(stored(key)) ?? '', files: [] }
  } catch {
    return { text: '', files: [] }
  }
}

function keepDraft(key: string, draft: Draft): void {
  if (draft.text || draft.files.length) drafts.set(key, draft)
  else drafts.delete(key)
  try {
    if (draft.text) sessionStorage.setItem(stored(key), draft.text)
    else sessionStorage.removeItem(stored(key))
  } catch {
    // A browser that keeps nothing: the draft lives as long as the tab.
  }
}

export const hasDraft = (key: string) => {
  const draft = readDraft(key)
  return draft.text.trim() !== '' || draft.files.length > 0
}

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

export function Composer({
  conversation,
  thread,
  editing,
  lastOwn,
  onEdit,
  onSent,
  ref,
}: {
  conversation: Conversation
  thread?: string
  editing: Message | null
  /** The arrow up in an empty field changes this one. */
  lastOwn: () => Message | undefined
  onEdit: (message: Message | null) => void
  onSent?: () => void
  ref?: Ref<ComposerHandle>
}) {
  const { model, status, people, conversations, act, narrow } = useScreen()
  const key = thread ?? conversation.id
  const [draft, setDraftState] = useState<Draft>(() => readDraft(key))
  const [edit, setEdit] = useState('')
  const [caret, setCaret] = useState(0)
  const [goTo, setGoTo] = useState<{ at: number } | null>(null)
  const [chosen, setChosen] = useState(0)
  const [hidden, setHidden] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const field = useRef<HTMLTextAreaElement>(null)
  const picker = useRef<HTMLInputElement>(null)
  const latest = useRef(draft)

  const setDraft = (change: (draft: Draft) => Draft) => {
    latest.current = change(latest.current)
    keepDraft(key, latest.current)
    setDraftState(latest.current)
  }
  const text = editing ? edit : draft.text
  const setText = (next: string) => (editing ? setEdit(next) : setDraft((d) => ({ ...d, text: next })))

  const place = (next: string, at: number) => {
    setText(next)
    setCaret(at)
    setGoTo({ at })
  }
  // Before the next key is read: a caret that is put back later moves under the fingers of who types on.
  useLayoutEffect(() => {
    if (!goTo) return
    field.current?.focus()
    field.current?.setSelectionRange(goTo.at, goTo.at)
  }, [goTo])

  const editingId = editing?.id
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when another message is edited, not when it changes
  useEffect(() => {
    if (!editing) return
    setEdit(editing.text)
    setCaret(editing.text.length)
    setGoTo({ at: editing.text.length })
  }, [editingId])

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
      const id = `${Date.now()}-${Math.random()}`
      const stop = new AbortController()
      const tooLarge = file.size > status.max_file_bytes
      const empty = file.size === 0
      const error = tooLarge
        ? `Larger than ${formatBytes(status.max_file_bytes)}`
        : empty
          ? 'This is empty, or a folder'
          : null
      setDraft((d) => ({ ...d, files: [...d.files, { key: id, file, progress: 0, added: null, error, stop }] }))
      if (error) continue
      const change = (to: Partial<Pending>) =>
        setDraft((d) => ({ ...d, files: d.files.map((f) => (f.key === id ? { ...f, ...to } : f)) }))
      upload(model, conversation.id, file, (progress) => change({ progress }), stop.signal).then(
        (added) => change({ added, progress: 1 }),
        (e) => !stop.signal.aborted && change({ error: say(e) }),
      )
    }
    field.current?.focus()
  }

  useImperativeHandle(ref, () => ({ focus: () => field.current?.focus(), addFiles }))

  const uploading = !editing && draft.files.some((f) => !f.added && !f.error)
  const broken = !editing && draft.files.some((f) => f.error)
  const ready = editing
    ? edit.trim() !== '' && !saving
    : (text.trim() !== '' || draft.files.length > 0) && !uploading && !broken

  const send = async () => {
    if (!ready) return
    if (editing) {
      if (edit.trim() === editing.text.trim()) {
        onEdit(null)
        return
      }
      setSaving(true)
      if (await act(() => model.call('message::edit', { message: editing.id, text: edit.trim() }))) onEdit(null)
      setSaving(false)
      return
    }
    const before = latest.current
    setDraft(() => ({ text: '', files: [] }))
    setCaret(0)
    model.stoppedTyping(key)
    const sent = await act(() =>
      model.call('message::send', {
        conversation: conversation.id,
        text: before.text.trim(),
        files: before.files.map((f) => f.added?.id),
        ...(thread ? { thread } : {}),
      }),
    )
    if (sent) onSent?.()
    // What did not go is given back, unless the next message was begun.
    else if (!latest.current.text && latest.current.files.length === 0) setDraft(() => before)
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
      const everyone = ['channel', 'everyone', 'all'].some((w) => w.startsWith(query)) && conversation.people.length > 2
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
      return everyone
        ? [...found, { key: '*', insert: '@channel ', label: 'Everyone here', hint: '@channel' }]
        : found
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
  const placeholder = thread ? 'Reply…' : conversation.kind === 'direct' && conversation.people.length === 1 ? 'Write a note to yourself' : `Message ${where}`
  // A finger's Enter is a new line, as in every other app; the button sends.
  const touch = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches

  return (
    <div className="tc-composer">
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
            <Button onClick={() => onEdit(null)} size="sm" type="button" variant="secondary">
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
                ) : f.added ? (
                  <FileGlyph file={{ name: f.file.name, mime: f.file.type }} />
                ) : (
                  <LoaderCircle className="iii-ui-spin" size={16} />
                )}
                <span className="tc-upload__name" title={f.file.name}>
                  {f.file.name || 'Pasted file'}
                </span>
                <span className="tc-upload__state">
                  {f.error ?? (f.added ? formatBytes(f.file.size) : `${Math.round(f.progress * 100)}%`)}
                </span>
                <IconButton
                  label={`Take ${f.file.name} out`}
                  onClick={() => {
                    f.stop.abort()
                    setDraft((d) => ({ ...d, files: d.files.filter((x) => x.key !== f.key) }))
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
        <textarea
          aria-activedescendant={open ? `choice-${key}-${at}` : undefined}
          aria-autocomplete="list"
          aria-controls={open ? `choices-${key}` : undefined}
          aria-label={placeholder}
          enterKeyHint={touch ? 'enter' : 'send'}
          onChange={(e) => {
            setText(e.target.value)
            setCaret(e.target.selectionStart)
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
            if (e.key === 'Enter' && !e.shiftKey && !e.altKey && (!touch || e.metaKey || e.ctrlKey)) {
              e.preventDefault()
              void send()
            } else if (e.key === 'Escape' && editing) {
              e.preventDefault()
              e.stopPropagation()
              onEdit(null)
            } else if (e.key === 'ArrowUp' && !text && !editing) {
              const own = lastOwn()
              if (own) {
                e.preventDefault()
                onEdit(own)
              }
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
            {!touch && !narrow && text.trim() ? <span>Shift+Enter for a new line</span> : null}
          </span>
          <Button aria-label={editing ? 'Save' : 'Send'} disabled={!ready} size="icon-sm" title={editing ? 'Save' : 'Send'} type="submit" variant="primary">
            {editing ? <Check size={16} /> : <ArrowUp size={16} />}
          </Button>
        </div>
      </form>
    </div>
  )
}
