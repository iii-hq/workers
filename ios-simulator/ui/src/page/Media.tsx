import {
  Button,
  Dialog,
  DialogContent,
  DialogTitle,
  EmptyState,
  type Host,
  IconButton,
  ImageViewer,
  List,
  ListItem,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes, formatRelative } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { Film, Image, Trash2 } from '@iii-workers/icons'
import { useEffect, useId, useState } from 'react'
import { type Media, ON_MEDIA_CHANGED, type SimApi } from '../lib/api'

/**
 * Screenshots and recordings of one simulator, newest first, live on
 * `ios-simulator::on-media-changed`. Opening an item reads the file from the
 * worker in slices and shows it in the shared image viewer or a video
 * dialog; the blob URL is released when it closes.
 */
export function MediaPanel({
  host,
  api,
  udid,
  deviceFresh,
  onError,
}: {
  host: Host
  api: SimApi
  udid: string
  deviceFresh: boolean
  onError: (message: string) => void
}) {
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  const { data, loading, error, fresh, refresh } = useWorkerLive({
    iii: host.iii,
    sources: [
      {
        function_id: ON_MEDIA_CHANGED,
        filters: { 'input.tenant': { $eq: api.tenant }, 'input.udid': { $eq: udid } },
      },
    ],
    fetch: () => api.media(udid),
    handlerId: `iii::ios-simulator-ui::media::${instance}`,
    remember: ['ios-simulator::media::list', { tenant: api.tenant, udid }],
  })
  const [selected, show] = useState<Media | null>(null)
  const item = data?.some((entry) => entry.name === selected?.name) ? selected : null
  const [url, setUrl] = useState<string | null>(null)
  useEffect(() => {
    setUrl(null)
    if (!item) return
    const controller = new AbortController()
    let blob: string | undefined
    api.mediaUrl(item, controller.signal).then(
      (result) => {
        if (controller.signal.aborted) URL.revokeObjectURL(result)
        else {
          blob = result
          setUrl(result)
        }
      },
      (err) => {
        if (controller.signal.aborted) return
        show(null)
        onError(errorMessage(err))
      },
    )
    return () => {
      controller.abort()
      if (blob) URL.revokeObjectURL(blob)
    }
  }, [api, item, onError])

  const items = data ?? []
  const failure = error ? (
    <StatusPanel
      variant="alert"
      role="alert"
      headline="Could not list media"
      detail={error}
      action={<Button onClick={refresh}>Retry</Button>}
    />
  ) : null
  if (failure && !items.length) return failure
  if (loading && items.length === 0) {
    return (
      <div className="ios-ui-skeletons" aria-busy="true">
        <Skeleton className="ios-ui-skeleton-row" />
        <Skeleton className="ios-ui-skeleton-row" />
      </div>
    )
  }
  if (items.length === 0) {
    return (
      <EmptyState
        icon={Image}
        title="No screenshots or recordings"
        description="Use the camera and record buttons above; files land in this tenant's data folder."
      />
    )
  }

  return (
    <div className="ios-ui-media" data-unmount-when-left={item ? '' : undefined}>
      {failure}
      {!fresh ? <small>{loading ? 'Updating…' : 'Could not update media'}</small> : null}
      <List>
        {items.map((item) => (
          <ListItem
            key={item.name}
            as="div"
            role="button"
            tabIndex={0}
            leading={item.kind === 'screenshot' ? <Image size={16} aria-hidden /> : <Film size={16} aria-hidden />}
            label={item.kind === 'screenshot' ? 'Screenshot' : 'Recording'}
            description={`${formatRelative(item.created_ms)} ago · ${formatBytes(item.bytes)}`}
            onClick={() => show(item)}
            onKeyDown={(e) => {
              if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                e.preventDefault()
                show(item)
              }
            }}
            trailing={
              <IconButton
                label="Delete"
                disabled={!fresh || !deviceFresh}
                onClick={(e) => {
                  e.stopPropagation()
                  void api.deleteMedia(item.name).catch((err) => onError(errorMessage(err)))
                }}
              >
                <Trash2 size={16} aria-hidden />
              </IconButton>
            }
          />
        ))}
      </List>

      {item?.kind === 'screenshot' ? (
        <ImageViewer
          open
          onOpenChange={(next) => !next && show(null)}
          src={url}
          alt="Simulator screenshot"
          title={item.name}
          description={formatBytes(item.bytes)}
          unavailableReason={url ? undefined : 'Loading…'}
        />
      ) : null}
      {item?.kind === 'recording' ? (
        <Dialog open onOpenChange={(next) => !next && show(null)}>
          <DialogContent className="ios-ui-video-dialog">
            <DialogTitle>Recording · {formatBytes(item.bytes)}</DialogTitle>
            {url ? (
              // biome-ignore lint/a11y/useMediaCaption: a screen recording has no spoken track
              <video className="ios-ui-video" src={url} controls autoPlay playsInline />
            ) : (
              <Skeleton className="ios-ui-video-skeleton" />
            )}
          </DialogContent>
        </Dialog>
      ) : null}
    </div>
  )
}
