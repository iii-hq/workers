import { Button, IconButton, StatusBar, StatusPanel, Toolbar, useConfirm } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { ChevronLeft, House, Lock, Undo2 } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import { type RemoteApi, type RemoteDevice, type Source, system, whatClosingDoes } from './api'
import { createQueue } from './queue'
import { Screen } from './Screen'
import { usePicture } from './video'

/** Minutes, counted down. */
function useLeft(ends: number | undefined): number | null {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    if (!ends) return
    const timer = window.setInterval(() => setNow(Date.now()), 10_000)
    return () => window.clearInterval(timer)
  }, [ends])
  return ends ? Math.max(0, Math.ceil((ends - now) / 60_000)) : null
}

/** From here on a person hears that their phone goes back. */
const SOON = 10
const inWords = (minutes: number) =>
  minutes === 0 ? 'Ending' : minutes > 120 ? `${Math.floor(minutes / 60)} h left` : `${minutes} min left`

/** One open device of another computer: its live screen, its buttons, and closing it. */
export function RemoteStage({
  api,
  device,
  source,
  visible,
  onBack,
  onOpenChat,
}: {
  api: RemoteApi
  device: RemoteDevice
  source?: Source
  visible: boolean
  onBack?: () => void
  onOpenChat?: (chat: string) => void
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [again, setAgain] = useState(0)
  const [problem, setProblem] = useState<string | null>(null)
  const [closing, setClosing] = useState(false)
  const { picture, size } = usePicture(api, device, canvas, again, visible)
  const { confirm, dialog } = useConfirm()
  const queue = useMemo(
    () =>
      createQueue(
        (phase, x, y) => api.touch(device.id, phase, x, y),
        (error) => setProblem(errorMessage(error)),
      ),
    [api, device.id],
  )
  const press = (button: string) => queue.run(() => api.button(device.id, button))
  const android = device.platform === 'android'
  const left = useLeft(device.ends_ms)

  const close = async () => {
    const user = device.chat ? `The agent of “${device.chat.name ?? 'another chat'}” uses it. ` : ''
    const ok = await confirm({
      title: `Close ${device.model}?`,
      description: user + whatClosingDoes(device.closing),
      tone: device.closing === 'left_running' ? 'default' : 'danger',
      confirmLabel: 'Close',
    })
    if (!ok) return
    setClosing(true)
    try {
      await api.close(device)
    } catch (error) {
      setProblem(errorMessage(error))
      setClosing(false)
    }
  }

  return (
    <div className="devices-ui-stage">
      <Toolbar
        aria-label="Device controls"
        className="devices-ui-toolbar"
        end={
          <>
            {android ? (
              <IconButton label="Back" onClick={() => press('back')}>
                <Undo2 size={16} aria-hidden />
              </IconButton>
            ) : null}
            <IconButton label="Home" onClick={() => press('home')}>
              <House size={16} aria-hidden />
            </IconButton>
            <IconButton label="Lock" onClick={() => press('lock')}>
              <Lock size={16} aria-hidden />
            </IconButton>
            <Button variant="secondary" size="sm" disabled={closing} onClick={() => void close()}>
              {closing ? 'Closing…' : 'Close'}
            </Button>
          </>
        }
      >
        {onBack ? (
          <IconButton label="Back to the list" onClick={onBack}>
            <ChevronLeft size={16} aria-hidden />
          </IconButton>
        ) : null}
        <span className="devices-ui-title">{device.model}</span>
        <span className="devices-ui-crumb">
          {[source?.name, system(device.platform, device.version)].filter(Boolean).join(' · ')}
        </span>
      </Toolbar>
      {device.closing === 'given_back' && left !== null && left <= SOON ? (
        <StatusPanel
          role="status"
          className="devices-ui-problem"
          headline={
            left === 0
              ? 'This phone goes back now. It needs the command at the worker’s computer again.'
              : `This phone goes back in ${left} min, 8 hours after it was allowed. Then it needs the command at the worker’s computer again. Sign out of what you signed in to.`
          }
        />
      ) : null}
      {problem ? (
        <StatusPanel
          variant="alert"
          role="alert"
          className="devices-ui-problem"
          headline={problem}
          action={
            <Button variant="ghost" size="sm" onClick={() => setProblem(null)}>
              Dismiss
            </Button>
          }
        />
      ) : null}
      {device.chat ? (
        <div className="devices-ui-user" role="status">
          <span>The agent of “{device.chat.name ?? 'another chat'}” uses this device.</span>
          {onOpenChat ? (
            <Button variant="ghost" size="sm" onClick={() => device.chat && onOpenChat(device.chat.id)}>
              Open its chat
            </Button>
          ) : null}
        </div>
      ) : null}
      <Screen
        canvas={canvas}
        picture={picture}
        size={size}
        onTouch={queue.touch}
        onText={(text) => queue.run(() => api.type(device.id, text))}
        onKeys={(keys) => queue.run(() => api.key(device.id, keys))}
        onAgain={() => setAgain((n) => n + 1)}
      />
      <StatusBar as="footer" className="devices-ui-status" end={<span>Shift+Esc leaves the screen</span>}>
        {size ? (
          <span className="devices-ui-fact">
            {size.width}×{size.height}
          </span>
        ) : null}
        {left === null ? null : <span className="devices-ui-fact">{inWords(left)}</span>}
        {picture.state === 'stills' ? (
          <span>
            {device.picture === 'webrtc'
              ? 'One picture a second: this network lets no video through'
              : 'One picture a second: video needs HTTPS or a newer browser'}
          </span>
        ) : null}
      </StatusBar>
      {dialog}
    </div>
  )
}
