/*! From T3 Code (https://github.com/pingdotgg/t3code, commit 274cd86cac2), MIT License, Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. Changed for ADE. */

import { ContextMenu } from '@base-ui/react/context-menu'
import { type ReactElement, useState } from 'react'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import { base64ToBlob } from '@/lib/attachments/store'
import { copyTextToClipboard } from '@/lib/clipboard'
import { saveBlob } from '@/lib/save-blob'
import type { ExpandedImageItem } from './ExpandedImagePreview'

async function imageBytes({ src, blob }: ExpandedImageItem) {
  if (blob) return blob
  if (!src) throw new Error('Image unavailable')
  if (/^data:image\/[^,]+;base64,/i.test(src))
    return base64ToBlob(
      src.slice(src.indexOf(',') + 1),
      src.slice(5, src.indexOf(';')),
    )
  const response = await fetch(src)
  if (!response.ok) throw new Error('Image unavailable')
  const bytes = await response.blob()
  if (!bytes.type.startsWith('image/')) throw new Error('Not an image')
  return bytes
}

async function png(source: ExpandedImageItem) {
  const bitmap = await createImageBitmap(await imageBytes(source))
  try {
    if (bitmap.width * bitmap.height > 64000000)
      throw new Error('Image too large to copy')
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('No canvas')
    ctx.drawImage(bitmap, 0, 0)
    return await canvas.convertToBlob({ type: 'image/png' })
  } finally {
    bitmap.close()
  }
}

export function MediaActions({
  source,
  children,
  onMenuChange,
}: {
  source: ExpandedImageItem
  children: ReactElement
  onMenuChange?: (open: boolean) => void
}) {
  const [note, setNote] = useState('')
  const { place, src, openFile } = source
  const copy = async (text: string) => {
    if (!(await copyTextToClipboard(text)))
      throw new Error('Clipboard unavailable')
  }
  const action = (
    label: string,
    run: () => Promise<void>,
    disabled = false,
  ) => (
    <ChatMenuItem
      disabled={disabled}
      onClick={async () => {
        setNote(label + '…')
        try {
          await run()
          setNote('Done')
        } catch {
          setNote('Could not ' + label.toLowerCase())
        }
        setTimeout(() => setNote(''), 3000)
      }}
    >
      {label}
    </ChatMenuItem>
  )
  return (
    <ContextMenu.Root onOpenChange={onMenuChange}>
      <ContextMenu.Trigger render={children} />
      <ChatMenuContent>
        {place
          ? action('Copy full path', () => copy(place.path))
          : src && /^https?:/i.test(src)
            ? action('Copy URL', () => copy(src))
            : null}
        {place?.relative
          ? action('Copy relative path', () => copy(place.relative ?? ''))
          : null}
        {openFile ? (
          <ChatMenuItem onClick={openFile}>Open in file viewer</ChatMenuItem>
        ) : null}
        {action(
          'Save image',
          async () => saveBlob(await imageBytes(source), source.name),
          !src,
        )}
        {action(
          'Copy image',
          async () =>
            navigator.clipboard.write([
              new ClipboardItem({ 'image/png': png(source) }),
            ]),
          !src,
        )}
      </ChatMenuContent>
      {note ? (
        <span
          role="status"
          className="fixed bottom-4 left-1/2 z-50 -translate-x-1/2 rounded-md bg-popover px-3 py-2 text-sm text-popover-foreground shadow-md"
        >
          {note}
        </span>
      ) : null}
    </ContextMenu.Root>
  )
}
