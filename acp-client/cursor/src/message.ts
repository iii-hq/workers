import { fileURLToPath } from 'node:url'
import type { ContentBlock } from '@agentclientprotocol/sdk'
import { refused } from './errors.ts'
import type { Picture, UserMessage } from './sdk.ts'

/** What Cursor documents for the pictures of a message. */
const KINDS = ['image/png', 'image/jpeg', 'image/gif', 'image/webp']
const MAX_PICTURES = 5
const MAX_PICTURE_MB = 15

/** The longest line the worker may send: as many of the largest pictures as fit, in base64, and room for text. */
export const MAX_LINE_BYTES = Math.ceil((MAX_PICTURES * MAX_PICTURE_MB * 4) / 3 + 16) * 1024 * 1024

function pictureOf({ data, mimeType }: Picture): Picture {
  const kind = mimeType.toLowerCase()
  if (!KINDS.includes(kind)) throw refused(`Cursor takes PNG, JPEG, GIF and WebP pictures, not ${mimeType}.`)
  if ((data.length * 3) / 4 > MAX_PICTURE_MB * 1024 * 1024) {
    throw refused(`Cursor takes pictures of up to ${MAX_PICTURE_MB} MB, and this one is larger.`)
  }
  return { data, mimeType: kind }
}

/** A message as the SDK takes it: text, with links to files as their paths, and pictures. */
export function messageOf(prompt: ContentBlock[]): string | UserMessage {
  const lines: string[] = []
  const images: Picture[] = []
  for (const block of prompt) {
    if (block.type === 'text') lines.push(block.text)
    else if (block.type === 'resource_link') {
      lines.push(block.uri.startsWith('file:') ? fileURLToPath(block.uri) : block.uri)
    } else if (block.type === 'image') images.push(pictureOf(block))
    else throw refused(`Grok Build (Cursor) takes text, pictures and links to files, not "${block.type}".`)
  }
  if (images.length > MAX_PICTURES) {
    throw refused(`Cursor takes up to ${MAX_PICTURES} pictures in one message, and this one has ${images.length}.`)
  }
  const text = lines.join('\n')
  return images.length ? { text, images } : text
}
