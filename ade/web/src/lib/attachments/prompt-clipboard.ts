/**
 * A prompt on the clipboard with its attachments, so it pastes whole into
 * another chat.
 *
 * Copying a prompt used to put only its words on the clipboard: the files
 * attached to it stayed behind, from a sent message's Copy button and from a
 * draft selected in the composer alike. The words still go as `text/plain`
 * (pasting into any other app gives the prompt), and beside them goes a
 * second entry under `PROMPT_CLIPBOARD_MIME` naming the attachments. A
 * composer that finds it on a paste attaches the same files again.
 *
 * The entry carries references, never the bytes of a large file. Each
 * attachment is found again on paste from, in order:
 *
 * 1. this tab's memory of the copy (`token`): the chips themselves, `File`
 *    and preview included, so a draft's unsent PDF pastes whole;
 * 2. the session store (`sessionId` + `attachmentId`): the original bytes of
 *    anything already stored, from another tab or after a reload;
 * 3. the chip's preview data URL: the small images and text files that have
 *    one, when the store cannot answer.
 *
 * An attachment none of these can produce is left out; the paste still
 * brings the words and every attachment that could be found.
 *
 * Each attachment also carries its `offset`: where its chip sat in the
 * copied text (`placement.ts`). A paste cuts the words there and lays the
 * chip back in the same place. An entry without offsets (an older copy)
 * pastes as it always did, every chip where the paste begins.
 */

import { getAttachment } from '@/lib/sessions/api'
import type { Attachment } from '@/types/chat'
import { attachmentsFromFiles } from './from-files'
import { isOffset } from './placement'
import { base64ToBlob, type GetAttachmentResponse } from './store'

/** The clipboard type the prompt entry rides under, beside `text/plain`. */
export const PROMPT_CLIPBOARD_MIME = 'application/x-iii-prompt'

/** One attachment as the clipboard names it. */
export interface PromptClipboardAttachment {
  name: string
  type: string
  size: number
  /** The session whose store holds the bytes under `attachmentId`. */
  sessionId?: string
  attachmentId?: string
  dataUrl?: string
  /** Where the chip sat in the copied `text/plain`, as a UTF-16 index. */
  offset?: number
}

export interface PromptClipboardPayload {
  v: 1
  /** Keys this tab's memory of the copy (see `rememberCopy`). */
  token: string
  attachments: PromptClipboardAttachment[]
}

/** How many copies this tab remembers the chips of. */
const REMEMBERED_COPIES = 8
const remembered = new Map<string, Attachment[]>()

function newToken(): string {
  return typeof crypto !== 'undefined' && 'randomUUID' in crypto
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random().toString(36).slice(2)}`
}

function rememberCopy(token: string, attachments: Attachment[]): void {
  remembered.set(token, attachments)
  while (remembered.size > REMEMBERED_COPIES) {
    const oldest = remembered.keys().next().value
    if (oldest === undefined) break
    remembered.delete(oldest)
  }
}

/**
 * The clipboard entry for `attachments`, remembered in this tab under a
 * fresh token. `sessionId` is the session their `attachmentId`s belong to;
 * each attachment's `offset` is its place in the copied text. `null` when
 * there is nothing to attach: plain text needs no entry.
 */
export function promptClipboardPayload(
  attachments: readonly Attachment[],
  sessionId?: string,
): PromptClipboardPayload | null {
  if (attachments.length === 0) return null
  const token = newToken()
  rememberCopy(token, [...attachments])
  return {
    v: 1,
    token,
    attachments: attachments.map((a) => ({
      name: a.name,
      type: a.type,
      size: a.size,
      ...(a.attachmentId && sessionId
        ? { sessionId, attachmentId: a.attachmentId }
        : {}),
      ...(a.dataUrl ? { dataUrl: a.dataUrl } : {}),
      ...(isOffset(a.offset) ? { offset: a.offset } : {}),
    })),
  }
}

/** Whether a pasted entry says where its chips go in the words. */
export function hasPromptOffsets(payload: PromptClipboardPayload): boolean {
  return payload.attachments.some((a) => isOffset(a.offset))
}

/** Put the prompt entry on a copy or cut event's clipboard. */
export function writePromptClipboard(
  data: DataTransfer,
  payload: PromptClipboardPayload,
): void {
  data.setData(PROMPT_CLIPBOARD_MIME, JSON.stringify(payload))
}

/** The prompt entry on a paste, if the clipboard holds a well-formed one. */
export function readPromptClipboard(
  data: DataTransfer | null | undefined,
): PromptClipboardPayload | null {
  const raw = data?.getData(PROMPT_CLIPBOARD_MIME)
  if (!raw) return null
  try {
    const parsed = JSON.parse(raw) as Partial<PromptClipboardPayload>
    if (
      parsed?.v !== 1 ||
      typeof parsed.token !== 'string' ||
      !Array.isArray(parsed.attachments)
    ) {
      return null
    }
    const attachments = parsed.attachments
      .filter(
        (a): a is PromptClipboardAttachment =>
          !!a && typeof a.name === 'string' && typeof a.type === 'string',
      )
      .map(({ offset, ...a }) => (isOffset(offset) ? { ...a, offset } : a))
    return attachments.length > 0
      ? { v: 1, token: parsed.token, attachments }
      : null
  } catch {
    return null
  }
}

/**
 * Copy `text` with its attachments, from a click (the Copy button on a sent
 * message). Writing a custom type needs a real `copy` event, so this runs
 * one: a hidden selection and `execCommand('copy')`, which also works on
 * insecure origins (`http://<LAN-IP>`) where `navigator.clipboard` is absent.
 * Returns `false` when the browser refused the copy.
 */
export function copyPromptWithAttachments(
  text: string,
  attachments: readonly Attachment[],
  sessionId?: string,
): boolean {
  if (typeof document === 'undefined') return false
  const payload = promptClipboardPayload(attachments, sessionId)
  let wrote = false
  const onCopy = (event: ClipboardEvent) => {
    if (!event.clipboardData) return
    event.preventDefault()
    event.stopImmediatePropagation()
    event.clipboardData.setData('text/plain', text)
    if (payload) writePromptClipboard(event.clipboardData, payload)
    wrote = true
  }
  const prior = document.activeElement
  // Safari fires `copy` only with something selected, so a hidden textarea
  // holds a selection for the length of the call. Inside an open modal the
  // focus trap would pull focus back out of the body, so it goes there.
  const holder = document.createElement('textarea')
  holder.value = text || ' '
  holder.setAttribute('readonly', '')
  holder.setAttribute('aria-hidden', 'true')
  holder.style.position = 'fixed'
  holder.style.left = '-9999px'
  const modal =
    prior instanceof HTMLElement
      ? prior.closest('[role="dialog"], [role="alertdialog"]')
      : null
  ;(modal ?? document.body).appendChild(holder)
  document.addEventListener('copy', onCopy, true)
  try {
    holder.focus({ preventScroll: true })
    holder.select()
    document.execCommand('copy')
  } catch {
    wrote = false
  } finally {
    document.removeEventListener('copy', onCopy, true)
    holder.remove()
    if (prior instanceof HTMLElement) prior.focus({ preventScroll: true })
  }
  return wrote
}

export type FetchStoredAttachment = (input: {
  session_id: string
  attachment_id: string
  include_data?: boolean
}) => Promise<GetAttachmentResponse | null>

function dataUrlToBlob(dataUrl: string, fallbackType: string): Blob | null {
  const match = /^data:([^;,]*)((?:;[^;,]*)*?)(;base64)?,(.*)$/s.exec(dataUrl)
  if (!match) return null
  const mime = match[1] || fallbackType
  try {
    if (match[3]) return base64ToBlob(match[4], mime)
    return new Blob([decodeURIComponent(match[4])], { type: mime })
  } catch {
    return null
  }
}

/** The bytes of an attachment, wherever they are; null when they are gone. */
export async function fileFor(
  entry: PromptClipboardAttachment,
  fetchStored: FetchStoredAttachment = getAttachment,
): Promise<File | null> {
  if (entry.sessionId && entry.attachmentId) {
    try {
      const stored = await fetchStored({
        session_id: entry.sessionId,
        attachment_id: entry.attachmentId,
        include_data: true,
      })
      if (stored?.data) {
        const mime = stored.attachment?.mime || entry.type
        // A message just sent has the picture's size behind its name.
        const name = stored.attachment?.name || entry.name
        return new File([base64ToBlob(stored.data, mime)], name, {
          type: mime,
        })
      }
    } catch {
      // The store is down or forgot it: the preview below may still do.
    }
  }
  if (entry.dataUrl) {
    const blob = dataUrlToBlob(entry.dataUrl, entry.type)
    if (blob) return new File([blob], entry.name, { type: blob.type })
  }
  return null
}

/**
 * Fresh composer chips for the attachments a pasted prompt names, one per
 * entry and in its slot (`null` for one that cannot be found): new ids, no
 * `attachmentId`, since a stored id belongs to the session it was copied
 * from and the send stores the bytes again under the chat they are pasted
 * into, and no `offset`, which is the copy's and not the draft's. Never
 * throws.
 */
export async function promptClipboardEntries(
  payload: PromptClipboardPayload,
  fetchStored: FetchStoredAttachment = getAttachment,
): Promise<Array<Attachment | null>> {
  const same = remembered.get(payload.token)
  const remembers = same?.length === payload.attachments.length
  const files: Array<{ file: File; name: string } | null> = []
  for (const [index, entry] of payload.attachments.entries()) {
    // The file itself doesn't know that its chip became `image-2.png`.
    const kept = remembers ? same?.[index]?.file : undefined
    const file = kept ?? (await fileFor(entry, fetchStored))
    files.push(file && { file, name: kept ? entry.name : file.name })
  }
  return Promise.all(
    files.map(async (found) => {
      if (!found) return null
      const [attachment] = await attachmentsFromFiles([found.file])
      return attachment ? { ...attachment, name: found.name } : null
    }),
  )
}

/**
 * Fresh composer chips for the attachments a pasted prompt names (see
 * `promptClipboardEntries`), with what cannot be found left out.
 */
export async function attachmentsFromPromptClipboard(
  payload: PromptClipboardPayload,
  fetchStored: FetchStoredAttachment = getAttachment,
): Promise<Attachment[]> {
  const entries = await promptClipboardEntries(payload, fetchStored)
  return entries.filter((a): a is Attachment => a !== null)
}
