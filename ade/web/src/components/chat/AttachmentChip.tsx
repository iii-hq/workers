import {
  Blocks,
  Download,
  File,
  Image as ImageIcon,
  Loader2,
  Pause,
  Play,
  TriangleAlert,
  X,
} from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import {
  ImageThumbnailButton,
  ImageViewer,
  useImageViewer,
} from '@/components/ui/ImageViewer'
import { Pressable } from '@/components/ui/Pressable'
import { useLazyAttachment } from '@/hooks/use-lazy-attachment'
import {
  type CachedAttachment,
  loadAttachment,
} from '@/lib/attachments/attachment-cache'
import { audioType, isRecording } from '@/lib/attachments/recording'
import { useSmallPicture } from '@/lib/attachments/small-picture'
import { base64ToBlob } from '@/lib/attachments/store'
import { slashCommandLabel } from '@/lib/slash-commands'
import { cn } from '@/lib/utils'
import type { Attachment } from '@/types/chat'

function chipIcon(type: string) {
  if (type === 'text/x-skill') return Blocks
  return File
}

/* A skill chip reads `/coder/index`: the `skill:` namespace stays hidden
 here as it is in the command pill and the palette. */
function chipName(attachment: Attachment): string {
  if (attachment.type === 'text/x-skill') {
    return `/${slashCommandLabel(attachment.name)}`
  }
  return attachment.name
}

interface AttachmentChipProps {
  attachment: Attachment
  onRemove?: (id: string) => void
  /**
   * The session whose store holds this attachment's original bytes. With it,
   * a chip carrying an `attachmentId` offers the original for download; the
   * composer's chips (not yet sent, bytes still local) leave it unset.
   */
  sessionId?: string
  /**
   * `composer` is the chip in a sentence, in the draft and after sending: the
   * picture small, or a glyph, a hairline, the name, and the remove button — no
   * size, so a row of them reads like words in the message. `default` is the transcript chip with its
   * thumbnail, size and download.
   */
  appearance?: 'default' | 'composer'
  /**
   * The send is still storing this file: a light sweeps across the chip
   * until it lands (transcript chips only).
   */
  uploading?: boolean
  className?: string
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes}b`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)}kb`
  return `${(bytes / (1024 * 1024)).toFixed(1)}mb`
}

/**
 * `true` for a picture whose bytes stayed in the store: the transcript read
 * left them out (see `fetchTranscript`) and the chip fetches them itself when
 * it scrolls into view. Needs a session to fetch from — a composer chip
 * restored from a parked draft has an id and no bytes too, but ChatView
 * hydrates that one into a `File` in the background and never passes
 * `sessionId` here.
 */
export function isLazyImage(
  attachment: Attachment,
  sessionId: string | undefined,
): boolean {
  return Boolean(
    sessionId &&
      attachment.attachmentId &&
      attachment.type.startsWith('image/') &&
      attachment.dataUrl === undefined &&
      attachment.file === undefined,
  )
}

export function AttachmentChip({
  attachment,
  onRemove,
  sessionId,
  appearance = 'default',
  uploading = false,
  className,
}: AttachmentChipProps) {
  const lazy = isLazyImage(attachment, sessionId)
  const stored = useLazyAttachment(sessionId, attachment.attachmentId, lazy)
  const viewable =
    attachment.type.startsWith('image/') &&
    (attachment.dataUrl !== undefined || attachment.file !== undefined || lazy)
  const Icon = chipIcon(attachment.type)
  const viewer = useImageViewer()
  const thumbnail =
    attachment.dataUrl ??
    (stored.state.phase === 'ready' ? stored.state.dataUrl : undefined)
  const src = useImageSource(attachment, viewer.open) ?? thumbnail
  const failed = lazy && stored.state.phase === 'failed'
  // A placeholder click asks for the bytes (or asks again after a failure)
  // rather than opening a viewer on nothing; once they are here it opens.
  const onThumbnailClick = () => {
    if (thumbnail) viewer.show()
    else stored.request()
  }
  // In the sentence the whole chip opens the picture, as soon as its bytes are
  // here or could not be had.
  const [wanted, setWanted] = useState(false)
  const waiting = lazy && !thumbnail && !failed
  const onChipClick = () => {
    if (lazy && !thumbnail) stored.request()
    const again = stored.state.phase === 'failed' && stored.state.retryable
    if (waiting || (lazy && again)) setWanted(true)
    else viewer.show()
  }
  const thumbnailTitle =
    stored.state.phase === 'failed'
      ? `could not load ${attachment.name} — ${stored.state.reason}${stored.state.retryable ? '; click to retry' : ''}`
      : attachment.name
  const image = attachment.type.startsWith('image/')
  const drawn = useSmallPicture(
    appearance === 'composer' && image && !thumbnail
      ? attachment.file
      : undefined,
  )
  const [broken, setBroken] = useState<string>()
  if (appearance === 'composer') {
    const small = image ? (thumbnail ?? drawn) : undefined
    // The same tile either way: nothing moves when the picture comes.
    const glyph =
      small && small !== broken ? (
        <img
          src={small}
          alt=""
          draggable={false}
          onError={() => setBroken(small)}
          // Its own edge, since it lies over the chip's.
          className="size-full rounded-l-md object-cover outline -outline-offset-1 outline-foreground/15"
        />
      ) : image ? (
        <ImageIcon size={16} aria-hidden className="text-ok" />
      ) : (
        <Icon size={16} aria-hidden className="text-ink-faint" />
      )
    return (
      <span
        ref={lazy ? stored.ref : undefined}
        data-attachment-chip="composer"
        className={cn(
          'inline-flex h-8 max-w-[min(28rem,100%)] items-center overflow-hidden rounded-md bg-surface font-inter text-sm text-ink ring-1 ring-inset ring-edge',
          (uploading || (wanted && waiting)) && 'upload-shine',
          className,
        )}
        {...(uploading ? { 'data-uploading': '', 'aria-busy': true } : {})}
      >
        {viewable ? (
          <>
            {/* The whole chip but its X opens the picture: a tap on the
                name is the only way to see it on a phone, which has no
                hover preview. */}
            <ImageThumbnailButton
              title={thumbnailTitle}
              onClick={onChipClick}
              className="h-full min-w-0 justify-start rounded-none"
            >
              <span className="flex size-8 shrink-0 items-center justify-center border-r border-edge">
                {glyph}
              </span>
              <span className="min-w-0 truncate px-2.5" title={attachment.name}>
                {chipName(attachment)}
              </span>
            </ImageThumbnailButton>
            <ImageViewer
              open={viewer.open || (wanted && !waiting)}
              onOpenChange={(open) => {
                setWanted(false)
                viewer.setOpen(open)
              }}
              src={src}
              alt={attachment.name}
              title={attachment.name}
              description={`${attachment.type.replace('image/', '')} · ${formatSize(attachment.size)}`}
              unavailableReason={
                stored.state.phase === 'failed'
                  ? `could not load the picture: ${stored.state.reason}`
                  : undefined
              }
            />
          </>
        ) : (
          <>
            <span className="flex size-8 shrink-0 items-center justify-center border-r border-edge">
              {glyph}
            </span>
            <span className="min-w-0 truncate px-2.5" title={attachment.name}>
              {chipName(attachment)}
            </span>
          </>
        )}
        {onRemove ? (
          <Pressable
            onClick={() => onRemove(attachment.id)}
            className="flex h-8 w-7 shrink-0 items-center justify-center text-ink-faint transition-colors hover:text-ink focus-visible:ring-2 focus-visible:ring-inset"
            aria-label={`remove ${attachment.name}`}
          >
            <X size={16} aria-hidden />
          </Pressable>
        ) : null}
      </span>
    )
  }
  return (
    <span
      ref={lazy ? stored.ref : undefined}
      className={cn(
        'inline-flex items-center gap-x-2 rounded-sm bg-surface px-2 py-1 font-mono text-xs text-ink max-w-65',
        uploading && 'upload-shine',
        className,
      )}
      {...(lazy ? { 'data-lazy-image': stored.state.phase } : {})}
      {...(uploading ? { 'data-uploading': '', 'aria-busy': true } : {})}
    >
      {viewable ? (
        <>
          <ImageThumbnailButton
            title={thumbnailTitle}
            onClick={onThumbnailClick}
            className="shrink-0"
          >
            {thumbnail ? (
              <img
                src={thumbnail}
                alt=""
                className="size-6 object-cover outline -outline-offset-1 outline-foreground/10"
              />
            ) : failed ? (
              <TriangleAlert size={16} aria-hidden className="text-warn" />
            ) : (
              <ImageIcon size={16} aria-hidden className="text-ink-faint" />
            )}
          </ImageThumbnailButton>
          <ImageViewer
            open={viewer.open}
            onOpenChange={viewer.setOpen}
            src={src}
            alt={attachment.name}
            title={attachment.name}
            description={`${attachment.type.replace('image/', '')} · ${formatSize(attachment.size)}`}
            unavailableReason={
              stored.state.phase === 'failed'
                ? `could not load the picture: ${stored.state.reason}`
                : undefined
            }
          />
        </>
      ) : sessionId &&
        attachment.attachmentId &&
        isRecording(attachment) ? (
        <PlayButton
          sessionId={sessionId}
          attachmentId={attachment.attachmentId}
          name={attachment.name}
        />
      ) : (
        <Icon size={16} aria-hidden className="text-ink-faint shrink-0" />
      )}
      <span className="truncate min-w-0">{chipName(attachment)}</span>
      <span className="text-ink-ghost tabular-nums shrink-0">
        {formatSize(attachment.size)}
      </span>
      {sessionId && attachment.attachmentId ? (
        <DownloadButton
          sessionId={sessionId}
          attachmentId={attachment.attachmentId}
          name={attachment.name}
        />
      ) : null}
      {onRemove ? (
        <Pressable
          onClick={() => onRemove(attachment.id)}
          className="text-ink-faint hover:text-accent-ink transition-colors shrink-0"
          aria-label={`remove ${attachment.name}`}
        >
          <X size={16} aria-hidden />
        </Pressable>
      ) : null}
    </span>
  )
}

/** How long a failed download keeps its warning before the arrow returns. */
const DOWNLOAD_FAILURE_DWELL_MS = 4000

type DownloadState =
  | { phase: 'idle' }
  | { phase: 'busy' }
  | { phase: 'failed'; reason: string }

/**
 * The bytes to hand back out, from the shared cache. A thumbnail the chip
 * already fetched is the same original, so a download after a scroll costs
 * no request; and the download's fetch, in turn, is the thumbnail's if the
 * chip has not scrolled in yet. `save` is the seam for tests, which have no
 * anchor to click. Rejects as `loadAttachment` does.
 */
export async function downloadStoredAttachment(
  sessionId: string,
  attachmentId: string,
  fallbackName: string,
  save: (blob: Blob, filename: string) => void = saveBlob,
): Promise<CachedAttachment> {
  const stored = await loadAttachment(sessionId, attachmentId)
  const blob = base64ToBlob(stored.data, stored.attachment.mime)
  save(blob, stored.attachment.name || fallbackName)
  return stored
}

/**
 * Hand the original back out. The bytes come from session-manager, not from
 * anything this tab kept: by the time a chip renders in the transcript the
 * `File` is gone (dropped on send, or never here after a reload), and the
 * store is the only copy.
 */
function DownloadButton({
  sessionId,
  attachmentId,
  name,
}: {
  sessionId: string
  attachmentId: string
  name: string
}) {
  const [state, setState] = useState<DownloadState>({ phase: 'idle' })
  const resetTimer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(resetTimer.current), [])

  const fail = (reason: string) => {
    setState({ phase: 'failed', reason })
    window.clearTimeout(resetTimer.current)
    resetTimer.current = window.setTimeout(
      () => setState({ phase: 'idle' }),
      DOWNLOAD_FAILURE_DWELL_MS,
    )
  }

  const download = async () => {
    if (state.phase === 'busy') return
    setState({ phase: 'busy' })
    try {
      await downloadStoredAttachment(sessionId, attachmentId, name)
      setState({ phase: 'idle' })
    } catch (err) {
      fail(err instanceof Error ? err.message : String(err))
    }
  }

  if (state.phase === 'failed') {
    return (
      <span
        role="status"
        title={`could not download ${name} — ${state.reason}`}
        className="text-warn shrink-0"
      >
        <TriangleAlert size={16} aria-hidden />
        <span className="sr-only">download failed: {state.reason}</span>
      </span>
    )
  }
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            onClick={() => void download()}
            disabled={state.phase === 'busy'}
            className="text-ink-faint hover:text-accent-ink transition-colors shrink-0"
            aria-label={`download ${name}`}
          >
            {state.phase === 'busy' ? (
              <Loader2 size={16} aria-hidden className="animate-spin" />
            ) : (
              <Download size={16} aria-hidden />
            )}
          </Pressable>
        }
      />
      <TooltipContent side="top">{`Download ${name}`}</TooltipContent>
    </Tooltip>
  )
}

/** The recording that was played last, of all chips. */
let heard: HTMLAudioElement | null = null

type PlayState =
  | { phase: 'idle' | 'busy' | 'playing' }
  | { phase: 'failed'; reason: string }

/**
 * Plays the recording a person sent, from the store as `DownloadButton` does.
 * Nothing is fetched before the first press. A press while it plays pauses, the
 * next one goes on from there, and a chip that leaves the screen falls silent.
 */
function PlayButton({
  sessionId,
  attachmentId,
  name,
}: {
  sessionId: string
  attachmentId: string
  name: string
}) {
  const [state, setState] = useState<PlayState>({ phase: 'idle' })
  const audio = useRef<HTMLAudioElement | null>(null)
  const gone = useRef(false)
  useEffect(() => {
    gone.current = false
    return () => {
      gone.current = true
      if (!audio.current) return
      audio.current.pause()
      URL.revokeObjectURL(audio.current.src)
      if (heard === audio.current) heard = null
      audio.current = null
    }
  }, [])

  const press = async () => {
    if (state.phase === 'busy') return
    if (state.phase === 'playing') {
      audio.current?.pause()
      return
    }
    try {
      if (!audio.current) {
        setState({ phase: 'busy' })
        const stored = await loadAttachment(sessionId, attachmentId)
        if (gone.current) return
        // One stored before its type was known has it in its name.
        const type = audioType({ name, type: stored.attachment.mime })
        const blob = base64ToBlob(stored.data, type)
        const player = new Audio(URL.createObjectURL(blob))
        player.onplay = () => {
          // One recording at a time.
          if (heard !== player) heard?.pause()
          heard = player
          setState({ phase: 'playing' })
        }
        player.onpause = () => setState({ phase: 'idle' })
        player.onended = () => setState({ phase: 'idle' })
        player.onerror = () => {
          setState({
            phase: 'failed',
            reason: player.error?.message || 'the browser cannot read it',
          })
        }
        audio.current = player
      }
      await audio.current.play()
    } catch (err) {
      // Paused again before it began.
      if (gone.current || (err as Error | null)?.name === 'AbortError') return
      const reason = err instanceof Error ? err.message : String(err)
      setState({ phase: 'failed', reason })
    }
  }

  const label =
    state.phase === 'failed'
      ? `Could not play ${name}: ${state.reason}. Click to try again`
      : `${state.phase === 'playing' ? 'Pause' : 'Play'} ${name}`
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            onClick={() => void press()}
            disabled={state.phase === 'busy'}
            className="text-ink-faint hover:text-accent-ink transition-colors shrink-0"
            aria-label={label}
          >
            {state.phase === 'busy' ? (
              <Loader2 size={16} aria-hidden className="animate-spin" />
            ) : state.phase === 'playing' ? (
              <Pause size={16} aria-hidden />
            ) : state.phase === 'failed' ? (
              <TriangleAlert size={16} aria-hidden className="text-warn" />
            ) : (
              <Play size={16} aria-hidden />
            )}
          </Pressable>
        }
      />
      <TooltipContent side="top">{label}</TooltipContent>
    </Tooltip>
  )
}

/**
 * The browser's save-as, driven from a Blob. The object URL is revoked once
 * the click has been dispatched; the download itself has already taken a
 * reference by then, and holding the URL longer would pin the bytes.
 */
function saveBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob)
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = filename
  anchor.rel = 'noopener'
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
  window.setTimeout(() => URL.revokeObjectURL(url), 0)
}

/** The preview data URL when one was kept, else an object URL over the File while the viewer is open. */
function useImageSource(
  attachment: Attachment,
  open: boolean,
): string | undefined {
  const [objectUrl, setObjectUrl] = useState<string | undefined>(undefined)
  const file = attachment.dataUrl ? undefined : attachment.file
  useEffect(() => {
    if (!open || !file) return
    const url = URL.createObjectURL(file)
    setObjectUrl(url)
    return () => {
      URL.revokeObjectURL(url)
      setObjectUrl(undefined)
    }
  }, [open, file])
  return attachment.dataUrl ?? objectUrl
}
