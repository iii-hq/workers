import { useState } from 'react'
import type { ItemAction } from '../types'
import { descriptionField, textField, titleField } from './files/actions'
import {
  changeDrafts,
  type Edit,
  ofEdit,
  type ReviewDrafts,
  readDrafts,
  useDrafts,
  withoutHistory,
} from './files/review-drafts'

export const TITLE = ':title'
export const DESCRIPTION = ':description'

function withEdit(
  { edits, ...drafts }: ReviewDrafts,
  name: string,
  edit: Edit | null,
): ReviewDrafts {
  const { [name]: _, ...others } = edits ?? {}
  const next = edit ? { ...others, [name]: edit } : others
  return Object.keys(next).length > 0 ? { ...drafts, edits: next } : drafts
}

const keep = (key: string, name: string, edit: Edit | null) =>
  changeDrafts(key, (drafts) => withEdit(drafts, name, edit))

/** Sent or thrown away: what stood there before goes too. */
const drop = (key: string, name: string) =>
  changeDrafts(key, (drafts) =>
    withoutHistory(withEdit(drafts, name, null), ofEdit(name)),
  )

/** As a text field gives it back. */
export const lines = (text: string) => text.replaceAll('\r\n', '\n')

/** The text of an edit right now. Unchanged it isn't kept: then it is `from`. */
export const readEdit = (key: string, name: string, from: string) => () =>
  readDrafts(key).edits?.[name]?.text ?? from

/** Whether a text was there before, whoever wrote it. */
const isRewrite = (edit: Edit) => !!edit.isRewrite || !!edit.from.trim()

const next = (before: Edit, from: string, text: string): Edit =>
  isRewrite(before) && !from.trim()
    ? { from, text, isRewrite: true }
    : { from, text }

/** `sent` is there now. Something written meanwhile stays, and began with it. */
export function dropEdit(key: string, name: string, sent: string): void {
  const before = readDrafts(key).edits?.[name]
  if (!before || before.text.trim() === sent.trim()) drop(key, name)
  else keep(key, name, next(before, sent, before.text))
}

/** Whose text an `edit` sent, and that text. */
export function editSent(
  action: ItemAction,
  extra: Record<string, unknown>,
  about?: string,
): [name: string, text: string] {
  if (about) return [about, String(extra[textField(action)] ?? '')]
  const title = extra[titleField(action) ?? 'title']
  return title === undefined
    ? [DESCRIPTION, String(extra[descriptionField(action) ?? 'body'] ?? '')]
    : [TITLE, String(title)]
}

/**
 * A text that is being changed. Once it says something else it is kept with
 * the other drafts: its place can be folded, moved or drawn anew.
 */
export function useEdit(key: string, name: string) {
  const [opened, setOpened] = useState<string | null>(null)
  const { edits, written } = useDrafts(key)
  const now: Edit | null =
    edits?.[name] ?? (opened === null ? null : { from: opened, text: opened })
  const edit = now && {
    ...now,
    isRewrite: isRewrite(now),
    /** Nothing is lost when it is closed. */
    isUntouched: now.text === now.from && !written?.[ofEdit(name)],
  }
  return {
    /** `null` while nobody changes it. */
    edit,
    begin: (text: string) => setOpened(lines(text)),
    write: (text: string) => {
      if (!edit) return
      const isSame = text === edit.from
      setOpened(isSame ? edit.from : null)
      // What Undo can still bring back needs what it began with beside it.
      const isKept = !isSame || !!readDrafts(key).written?.[ofEdit(name)]
      keep(key, name, isKept ? next(edit, edit.from, text) : null)
    },
    cancel: () => {
      drop(key, name)
      setOpened(null)
    },
    /** `text` is there now. */
    saved: (text: string) => {
      dropEdit(key, name, text)
      setOpened(null)
    },
  }
}
