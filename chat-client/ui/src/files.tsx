import { Button, IconButton, ImageViewer } from '@iii-dev/console-ui'
import { Download, FileArchive, FileCode, File as FileIcon, FileText, Film, ImageOff, Music } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import type { FileInfo, Message } from './api'
import { Tile } from './bits'
import { CodeBlock } from './code'
import { say } from './say'
import { useScreen } from './screen'
import { sizeOf } from './size'
import { content, isPicture, save } from './transfer'

export const MAX_PICTURE = 20 * 1024 * 1024

export function FileGlyph({ file, size = 16 }: { file: Pick<FileInfo, 'mime' | 'name'>; size?: number }) {
  const { mime, name } = file
  if (mime.startsWith('video/')) return <Film size={size} />
  if (mime.startsWith('audio/')) return <Music size={size} />
  if (/zip|tar|gzip|7z|rar/.test(mime)) return <FileArchive size={size} />
  if (/\.(ts|tsx|js|jsx|rs|py|go|java|c|h|cpp|sh|json|ya?ml|toml|css|html|sql)$/i.test(name))
    return <FileCode size={size} />
  if (/pdf|text|word|document/.test(mime)) return <FileText size={size} />
  return <FileIcon size={size} />
}

/** A picture's own size, no larger than the room it gets, so nothing moves when it arrives. */
function room(file: FileInfo): { width: number; height: number } {
  const [w, h] = [file.width ?? 320, file.height ?? 200]
  const scale = Math.min(1, 360 / w, 280 / h)
  return { width: Math.max(48, Math.round(w * scale)), height: Math.max(32, Math.round(h * scale)) }
}

/** A file of a message, read once it comes near the eye. `place` is where it is shown. */
export function useFile<T extends HTMLElement = HTMLElement>(message: Message, file: FileInfo) {
  const { model } = useScreen()
  const [blob, setBlob] = useState<Blob | null>(null)
  const [url, setUrl] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const place = useRef<T>(null)
  const [near, setNear] = useState(false)

  useEffect(() => {
    const element = place.current
    if (!element) return
    const watch = new IntersectionObserver(([entry]) => entry.isIntersecting && setNear(true), { rootMargin: '600px' })
    watch.observe(element)
    return () => watch.disconnect()
  }, [])

  // The id it is sent with is another than the one it waited with; the file is the same.
  const { id } = message
  // biome-ignore lint/correctness/useExhaustiveDependencies: the file decides, not the object that describes it
  useEffect(() => {
    if (!near) return
    let link: string | null = null
    let gone = false
    content(model, id, file).then(
      (blob) => {
        if (gone) return
        link = URL.createObjectURL(blob)
        setBlob(blob)
        setUrl(link)
        setError(null)
      },
      (e) => !gone && setError(say(e)),
    )
    return () => {
      gone = true
      if (link) URL.revokeObjectURL(link)
    }
  }, [near, model, id, file.id])

  return { place, blob, url, error }
}

function Picture({ message, file }: { message: Message; file: FileInfo }) {
  const { model } = useScreen()
  const { id } = message
  const { place, url, error } = useFile<HTMLButtonElement>(message, file)
  const [open, setOpen] = useState(false)
  const size = room(file)
  return (
    <>
      <button
        aria-label={`Open ${file.name}`}
        className="tc-picture"
        data-ready={url ? '' : undefined}
        onClick={() => setOpen(true)}
        ref={place}
        style={{ width: size.width, aspectRatio: `${size.width} / ${size.height}` }}
        title={file.name}
        type="button"
      >
        {url ? <img alt={file.name} src={url} /> : error ? <ImageOff size={16} /> : null}
      </button>
      {open ? (
        <ImageViewer
          actions={
            <IconButton label="Download" onClick={() => void content(model, id, file).then((b) => save(b, file.name))}>
              <Download size={16} />
            </IconButton>
          }
          alt={file.name}
          description={sizeOf(file.size)}
          onOpenChange={setOpen}
          open
          src={url}
          title={file.name}
          unavailableReason={error ?? undefined}
        />
      ) : null}
    </>
  )
}

function Attachment({ message, file }: { message: Message; file: FileInfo }) {
  const { model, act } = useScreen()
  const [progress, setProgress] = useState<number | null>(null)
  return (
    <div className="tc-file">
      <Tile>
        <FileGlyph file={file} size={20} />
      </Tile>
      <span className="tc-file__about">
        <span className="tc-file__name" title={file.name}>
          {file.name}
        </span>
        <span className="tc-file__size">
          {progress === null ? sizeOf(file.size) : `Downloading, ${Math.round(progress * 100)}%`}
        </span>
      </span>
      <Button
        aria-label={`Download ${file.name}`}
        disabled={progress !== null}
        onClick={() =>
          void act(async () => {
            setProgress(0)
            try {
              save(await content(model, message.id, file, setProgress), file.name)
            } finally {
              setProgress(null)
            }
          })
        }
        className="tc-file__get"
        size="icon-sm"
        title="Download"
        variant="quiet"
      >
        <Download size={18} />
      </Button>
    </div>
  )
}

/** This much is read by itself, to show how it begins. */
const MAX_TEXT = 64 * 1024
const LINES = 8
const TEXT =
  /\.(txt|md|csv|log|ts|tsx|js|jsx|mjs|rs|py|go|java|kt|rb|php|c|h|cpp|cs|sh|json|ya?ml|toml|ini|css|html|xml|sql|diff|patch)$/i
export const isText = (file: Pick<FileInfo, 'mime' | 'name' | 'size'>) =>
  file.size > 0 && file.size <= MAX_TEXT && (file.mime.startsWith('text/') || TEXT.test(file.name))

/** How a text file begins, under its name. */
function Beginning({ message, file }: { message: Message; file: FileInfo }) {
  const { place, blob } = useFile<HTMLDivElement>(message, file)
  const [text, setText] = useState<string | null>(null)
  useEffect(() => {
    let here = true
    // What only says that it is text is not shown.
    void blob?.text().then((read) => here && setText(read.includes('\0') ? null : read.trimEnd()))
    return () => {
      here = false
    }
  }, [blob])
  return (
    <div className="tc-file-text" ref={place}>
      {text ? (
        <CodeBlock code={text} fold={LINES} folded={LINES} language={/\.(\w+)$/.exec(file.name)?.[1] ?? ''} />
      ) : null}
    </div>
  )
}

export function Files({ message }: { message: Message }) {
  // What was spoken has a player.
  const files = message.files.filter((file) => file.id !== message.voice?.file.id)
  if (files.length === 0) return null
  return (
    <div className="tc-files">
      {files.map((file) =>
        isPicture(file) && file.size <= MAX_PICTURE ? (
          <Picture file={file} key={file.id} message={message} />
        ) : isText(file) ? (
          <div className="tc-file-group" key={file.id}>
            <Attachment file={file} message={message} />
            <Beginning file={file} message={message} />
          </div>
        ) : (
          <Attachment file={file} key={file.id} message={message} />
        ),
      )}
    </div>
  )
}
