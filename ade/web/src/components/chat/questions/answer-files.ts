/**
 * Files in an answer. They take the way a message's files take: stored with
 * the session as soon as they are attached, then sent as references, with a
 * picture's pixels beside its own.
 */
import { releaseRemovedDraftAttachments } from '@/lib/attachments/draft-attachments'
import { hydrateDraftAttachments } from '@/lib/attachments/draft-hydrate'
import { classifyAttachment, expandAttachments } from '@/lib/attachments/index'
import {
  type FileBlock,
  fileBlockFromAttachment,
  uploadAttachments,
} from '@/lib/attachments/store'
import type { AskAnswer, AskEntry } from '@/lib/backend/ask-questions'
import type { HarnessImageBlock } from '@/lib/backend/harness-send'
import type { Attachment } from '@/types/chat'
import { isClosed, readDraft, writeAnswer } from './answer-drafts'
import { askAnswers } from './pending-user-inputs'

/** Uploads on their way, by chip id: a send waits for them, never repeats. */
const uploads = new Map<string, Promise<string>>()

function store(sessionId: string, file: Attachment): Promise<string> {
  if (file.attachmentId) return Promise.resolve(file.attachmentId)
  const running = uploads.get(file.id)
  if (running) return running
  const upload = uploadAttachments(sessionId, [file])
    .then(({ uploaded: [done], failures: [failure] }) => {
      if (done) return done.attachmentId
      throw new Error(
        `Could not store ${file.name}: ${failure?.reason ?? 'its contents are gone'}.`,
      )
    })
    .finally(() => uploads.delete(file.id))
  uploads.set(file.id, upload)
  return upload
}

const answerAt = (key: string, index: number) =>
  readDraft(key).answers[index] ?? {}

/** Give a chip its stored id, or let the copy go when the chip has gone. */
function link(
  sessionId: string,
  key: string,
  index: number,
  file: Attachment,
  attachmentId: string,
): void {
  const answer = isClosed(key) ? {} : answerAt(key, index)
  if (!answer.files?.some((each) => each.id === file.id)) {
    const stored = { ...file, attachmentId }
    void releaseRemovedDraftAttachments(sessionId, [stored], [], 'remove')
    return
  }
  writeAnswer(key, index, {
    ...answer,
    files: answer.files.map((each) =>
      each.id === file.id ? { ...each, attachmentId } : each,
    ),
  })
}

/** The chips under the question on screen changed. */
export function changeFiles(
  sessionId: string,
  key: string,
  index: number,
  next: readonly Attachment[],
): void {
  const answer = answerAt(key, index)
  const before = answer.files ?? []
  const files = next.map((file) => ({
    ...before.find((each) => each.id === file.id),
    ...file,
  }))
  writeAnswer(key, index, { ...answer, files })
  void releaseRemovedDraftAttachments(sessionId, [...before], files, 'remove')
  for (const file of files) {
    if (file.attachmentId || uploads.has(file.id)) continue
    // One that fails is tried again, and explained, when the answer is sent.
    store(sessionId, file).then(
      (id) => link(sessionId, key, index, file, id),
      () => {},
    )
  }
}

/** The harness takes this much picture data in one answer, as it is sent. */
const MAX_PICTURE_CHARS = 6 * 1024 * 1024

type Block = HarnessImageBlock | FileBlock

/** The content blocks of one answer's files. Throws rather than leave one out. */
async function blocksOf(
  sessionId: string,
  key: string,
  index: number,
  vision: boolean | undefined,
): Promise<{ files: Block[]; pictures: HarnessImageBlock[] }> {
  const files: (Attachment & { attachmentId: string })[] = []
  for (const { id } of answerAt(key, index).files ?? []) {
    // As it is now: its upload may have come through while another one ran.
    const file = answerAt(key, index).files?.find((each) => each.id === id)
    if (!file) continue
    const attachmentId = await store(sessionId, file)
    if (!file.attachmentId) link(sessionId, key, index, file, attachmentId)
    files.push({ ...file, attachmentId })
  }
  const pictures =
    vision === false
      ? []
      : files.filter((file) => classifyAttachment(file) === 'image')
  // After a reload a chip has no bytes: a picture's come from the store.
  const bytes = await hydrateDraftAttachments(sessionId, pictures)
  const { images } = await expandAttachments(
    pictures.map((file) => ({ ...file, ...bytes.get(file.id) })),
  )
  return { files: files.map(fileBlockFromAttachment), pictures: images }
}

/**
 * The answers as they are sent, every file stored first. `unseen` counts the
 * pictures past the harness's limit: they go as files the agent can open.
 */
export async function answersWithFiles(
  sessionId: string,
  key: string,
  { questions }: Pick<AskEntry, 'questions'>,
  vision: boolean | undefined,
): Promise<{ answers: AskAnswer[]; unseen: number }> {
  const answers = askAnswers(questions, readDraft(key).answers)
  if (!answers) throw new Error('A question still needs its answer.')
  const sent: AskAnswer[] = []
  let [room, unseen] = [MAX_PICTURE_CHARS, 0]
  for (const [at, answer] of answers.entries()) {
    const { files, pictures } = await blocksOf(sessionId, key, at, vision)
    const shown = pictures.filter(({ data }) => {
      if (data.length > room) return false
      room -= data.length
      return true
    })
    unseen += pictures.length - shown.length
    const attachments = [...files, ...shown]
    sent.push(attachments.length > 0 ? { ...answer, attachments } : answer)
  }
  return { answers: sent, unseen }
}
