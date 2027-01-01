/** What a person does with a recording: it goes to the Chat, to Storage, or away from the engine. */

import { iii } from '@iii-dev/native-ui'
import { hostOf } from './address'
import { browser, type Conversation, type Moment, type Recording, type Step } from './api'
import { addressOf, long, quoted, readable, short, stamp } from './format'

/** The most of a video that one message to the iii app holds: 8 MiB of it is text, and base64 a third longer. */
export const MESSAGE_MOST = 6_000_000
/** The most of one that the iii app fetches by itself (limits.maxFileBytes), to play it or, from catalogue 7, to give on. */
export const FETCH_MOST = 100 * 1024 * 1024

/** Too large for a message: only the iii app can take it, out of the worker. */
export const isLarge = (rec: Recording): boolean => rec.bytes > MESSAGE_MOST

/** Where the iii app reads its video. */
export const videoOf = (rec: Recording) => ({ fn: 'browser::recording::read', payload: { recording_id: rec.id } })

const MOST_MOMENTS = 40

/** What was done in it, as far as anybody says; `steps` are those of its tab, for a worker that keeps none with it. */
export function momentsOf(rec: Recording, steps: readonly Step[]): Moment[] {
  if (rec.moments) return rec.moments
  const end = rec.ended ?? rec.started + rec.ms
  return steps
    .filter((s) => s.began >= rec.started && s.began <= end)
    .map((s) => ({ at: s.began - rec.started, text: s.text }))
    .sort((a, b) => a.at - b.at)
}

/** For an agent, who can't watch it: what it is, what was done in it, and how to its file. */
export function toShow(rec: Recording, moments: readonly Moment[]): string {
  const url = rec.url ? ` (${quoted(addressOf(rec.url))})` : ''
  const lines = [
    `Look at this recording of ${rec.title ? quoted(short(rec.title, 200)) : 'a page'}${url}: ${long(rec.ms)}, ${rec.width} × ${rec.height}.`,
  ]
  if (moments.length) {
    lines.push('', 'What was done in it:', '')
    for (const m of moments.slice(0, MOST_MOMENTS))
      lines.push(`- ${long(m.at)} ${m.text ? quoted(short(m.text, 200)) : 'a tap'}`)
    if (moments.length > MOST_MOMENTS) lines.push(`- and ${moments.length - MOST_MOMENTS} more`)
  }
  lines.push(
    '',
    `It is \`${rec.id}\`: \`browser::recording::get\` says where its file is, and ffmpeg takes pictures from it.`,
  )
  if (rec.kept?.uri) lines.push('', `A copy of it: ${rec.kept.uri}`)
  return lines.join('\n')
}

/** Its conversation: whose agent made it, when the worker says so. */
export const madeIn = (rec: Recording): Conversation | undefined => rec.by?.conversation

const fileName = (rec: Recording) =>
  `recording-${hostOf(rec.url ?? '').replace(/[^a-z0-9.-]+/g, '-') || 'page'}-${stamp(rec.started)}.${rec.format}`

/**
 * What the iii app gives on: its bytes, read in parts, or, of a large one, where they are. Null once nobody `wants` it
 * any more.
 */
export async function fileOf(rec: Recording, wants: () => boolean) {
  const named = { mime: rec.format === 'webm' ? 'video/webm' : 'video/mp4', filename: fileName(rec) }
  if (isLarge(rec)) return { file: videoOf(rec), ...named }
  const parts: string[] = []
  let read = 0
  do {
    const { data, size } = await browser.readRecording(rec.id, read)
    if (!wants()) return null
    read += data ? bytesOf(data) : 0
    // Nothing came, the file is no more the one that was listed, or a part in the middle can't be joined to the next.
    if (!data || size !== rec.bytes || (data.includes('=') && read < size))
      throw new Error("The video couldn't be read whole")
    parts.push(data)
  } while (read < rec.bytes)
  return { data: parts.join(''), ...named }
}

const bytesOf = (base64: string) => (base64.length / 4) * 3 - (base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0)

/** Puts a copy in Storage, in the bucket the person names where there are several, if they are still `here` to be asked. */
export async function keep(rec: Recording, here: () => boolean): Promise<void> {
  try {
    await browser.keepRecording(rec.id)
  } catch (err) {
    const words = readable(err)
    // The worker names them, and nothing here can list them. These are its words in `the_bucket`
    // (browser/src/recorder/keep.rs): a test reads them there, and fails when they part.
    if (!/several buckets/i.test(words)) throw err
    const which = words.replace(/;.*$/s, '')
    if (!here()) throw new Error(`The recording isn't saved: ${which}`)
    const bucket = await iii.ui.prompt({
      title: 'Save it in which bucket?',
      message: `${which}.`,
      confirm: 'Save',
      mono: true,
    })
    if (bucket?.trim()) await browser.keepRecording(rec.id, bucket.trim())
  }
}
