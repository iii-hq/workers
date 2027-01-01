/** A file or a link in a list of them: a small picture or its kind, its name, who sent it, and what can be done. */

import { IconButton, ImageViewer, ListItem } from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { ArrowRight, Download, Globe, MessageSquareText } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import type { FileInfo, SentItem } from './api'
import { Tile, useWhen } from './bits'
import { FileGlyph, MAX_PICTURE } from './files'
import { readLink } from './links'
import { say } from './say'
import { useScreen } from './screen'
import { firstName } from './telling'
import { content, isPicture, save } from './transfer'

/** An address that leads to a page, and nowhere else. */
export const isPage = (url: string | null): url is string => !!url && /^https?:\/\//i.test(url)

/** The content of a picture, once it is wanted. */
function usePicture(message: string, file: FileInfo, wanted: boolean) {
  const { model } = useScreen()
  const [url, setUrl] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    if (!wanted) return
    let link: string | null = null
    let gone = false
    content(model, message, file).then(
      (blob) => {
        if (gone) return
        link = URL.createObjectURL(blob)
        setUrl(link)
      },
      (e) => !gone && setError(say(e)),
    )
    return () => {
      gone = true
      if (link) URL.revokeObjectURL(link)
    }
  }, [wanted, model, message, file.id])
  return { url, error }
}

function Thumb({ message, file }: { message: string; file: FileInfo }) {
  const place = useRef<HTMLSpanElement>(null)
  const [near, setNear] = useState(false)
  useEffect(() => {
    const element = place.current
    if (!element) return
    const watch = new IntersectionObserver(([entry]) => entry.isIntersecting && setNear(true), { rootMargin: '200px' })
    watch.observe(element)
    return () => watch.disconnect()
  }, [])
  const { url } = usePicture(message, file, near)
  return url ? (
    <span className="tc-thumb">
      <img alt="" src={url} />
    </span>
  ) : (
    <span ref={place}>
      <Tile>
        <FileGlyph file={file} />
      </Tile>
    </span>
  )
}

function Viewer({
  message,
  file,
  onClose,
  onGo,
}: {
  message: string
  file: FileInfo
  onClose: () => void
  onGo: () => void
}) {
  const { url, error } = usePicture(message, file, true)
  const { model } = useScreen()
  return (
    <ImageViewer
      actions={
        <>
          <IconButton label="Go to the message" onClick={onGo}>
            <ArrowRight size={16} />
          </IconButton>
          <IconButton
            label="Download"
            onClick={() => void content(model, message, file).then((b) => save(b, file.name))}
          >
            <Download size={16} />
          </IconButton>
        </>
      }
      alt={file.name}
      description={formatBytes(file.size)}
      onOpenChange={(open) => !open && onClose()}
      open
      src={url}
      title={file.name}
      unavailableReason={error ?? undefined}
    />
  )
}

export function SentRow({ item: it }: { item: SentItem }) {
  const { model, act, openConversation, openThread, openLink } = useScreen()
  const when = useWhen()
  const [progress, setProgress] = useState<number | null>(null)
  const [open, setOpen] = useState(false)
  const { file } = it
  // One to a message of the chat: its address says nothing to anybody, and it opens here.
  const to = file ? null : readLink(it.url ?? '')
  const picture = file && isPicture(file) && file.size <= MAX_PICTURE
  const go = () => {
    setOpen(false)
    openConversation(it.conversation, it.thread ?? it.message, !it.thread)
    if (it.thread) openThread(it.thread)
  }
  const download = () =>
    act(async () => {
      if (!file || progress !== null) return
      setProgress(0)
      try {
        save(await content(model, it.message, file, setProgress), file.name)
      } finally {
        setProgress(null)
      }
    })
  const press = () => {
    if (picture) setOpen(true)
    else if (file) void download()
    else if (to) void openLink(to)
    else if (isPage(it.url)) window.open(it.url, '_blank', 'noopener,noreferrer')
  }
  const sent = `${firstName(it.person.display_name)}, ${when.short(it.at)}`
  const about = file
    ? `${sent} · ${progress === null ? formatBytes(file.size) : `${Math.round(progress * 100)}%`}`
    : to
      ? sent
      : `${it.host} · ${sent}`
  return (
    <li>
      <ListItem
        className="tc-person"
        description={about}
        label={to ? 'A message' : it.name}
        leading={
          picture ? (
            <Thumb file={file} message={it.message} />
          ) : (
            <Tile>{file ? <FileGlyph file={file} /> : to ? <MessageSquareText size={16} /> : <Globe size={16} />}</Tile>
          )
        }
        onClick={press}
        title={file ? it.name : to ? undefined : (it.url ?? undefined)}
      />
      {file ? (
        <IconButton
          disabled={progress !== null}
          label={`Download ${it.name}`}
          onClick={() => void download()}
          size="sm"
        >
          <Download size={16} />
        </IconButton>
      ) : (
        <IconButton label="Go to the message" onClick={go} size="sm">
          <ArrowRight size={16} />
        </IconButton>
      )}
      {open && file ? <Viewer file={file} message={it.message} onClose={() => setOpen(false)} onGo={go} /> : null}
    </li>
  )
}
