/* Sound and video with the browser's own player. It waits for a click: a file
   never starts by itself, and not when its tab comes back either. */

import { FileMusic, FileVideo } from '@iii-workers/icons'
import { type ReactNode, useLayoutEffect, useRef, useState } from 'react'
import { PaneNotice } from './PaneNotice'
import { type PreviewState, previewPlace } from './preview-state'

export interface MediaPlace {
  /** Seconds played when the tab was left. */
  time: number
  /** Whoever would replace the file waits while it plays. */
  playing: boolean
}

/** Give the player its file. The returned function takes it away again, which
    also stops the sound: a removed player would hold on to the file. */
export function attachMedia(media: HTMLMediaElement, url: string, place: Partial<MediaPlace>): () => void {
  let ready = false
  const onReady = () => {
    ready = true
    if (place.time !== undefined && place.time < media.duration) media.currentTime = place.time
  }
  const onPlay = () => {
    place.playing = true
  }
  const onPause = () => {
    place.playing = false
  }
  media.addEventListener('loadedmetadata', onReady)
  media.addEventListener('play', onPlay)
  media.addEventListener('pause', onPause)
  media.src = url
  return () => {
    media.removeEventListener('loadedmetadata', onReady)
    media.removeEventListener('play', onPlay)
    media.removeEventListener('pause', onPause)
    place.playing = false
    if (ready) place.time = media.currentTime
    media.pause()
    media.removeAttribute('src')
    media.load()
  }
}

export function MediaPreview({
  kind,
  url,
  name,
  state,
  waysOn,
}: {
  kind: 'audio' | 'video'
  url: string
  name: string
  state: PreviewState
  waysOn?: ReactNode
}) {
  const audio = useRef<HTMLAudioElement>(null)
  const video = useRef<HTMLVideoElement>(null)
  const [failed, setFailed] = useState(false)
  useLayoutEffect(() => {
    const media = audio.current ?? video.current
    return media === null ? undefined : attachMedia(media, url, previewPlace<MediaPlace>(state))
  }, [url, state])
  if (failed) {
    return (
      <PaneNotice
        Icon={kind === 'audio' ? FileMusic : FileVideo}
        title="This file cannot be played"
        path={name}
        detail="It is damaged, or this browser does not know its format."
        actions={waysOn}
      />
    )
  }
  const shared = { controls: true, preload: 'metadata', 'aria-label': name, onError: () => {
      // A player that failed plays nothing, whatever it said last.
      previewPlace<MediaPlace>(state).playing = false
      setFailed(true)
    } } as const
  return (
    <div className="shui-media-preview">
      {/* biome-ignore lint/a11y/useMediaCaption: a file on disk brings no captions */}
      {kind === 'audio' ? <audio ref={audio} {...shared} /> : <video ref={video} playsInline {...shared} />}
    </div>
  )
}
