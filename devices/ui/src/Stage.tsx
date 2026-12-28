import { Button, IconButton, StatusBar, StatusPanel, Toolbar, useConfirm } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { ChevronLeft, House, Lock, Undo2 } from '@iii-workers/icons'
import { useMemo, useRef, useState } from 'react'
import { type Device, type DevicesApi, system } from './api'
import { createQueue } from './queue'
import { Screen } from './Screen'
import { usePicture } from './video'

/** One open device: its live screen, its buttons, and giving it back. */
export function Stage({
  api,
  device,
  onBack,
  onOpenChat,
}: {
  api: DevicesApi
  device: Device
  onBack?: () => void
  onOpenChat?: (chat: string) => void
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [again, setAgain] = useState(0)
  const [problem, setProblem] = useState<string | null>(null)
  const [closing, setClosing] = useState(false)
  const { picture, size } = usePicture(api, device.id, canvas, again)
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

  const giveBack = async () => {
    const ok = await confirm({
      title: `Give ${device.model} back?`,
      description: device.chat
        ? `The agent of “${device.chat.name ?? 'another chat'}” uses it. It is deleted with all that is on it.`
        : 'It is deleted with all that is on it.',
      tone: 'danger',
      confirmLabel: 'Give back',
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
            <Button variant="secondary" size="sm" disabled={closing} onClick={() => void giveBack()}>
              {closing ? 'Giving back…' : 'Give back'}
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
        <span className="devices-ui-crumb">{system(device.platform, device.version)}</span>
      </Toolbar>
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
        {picture.state === 'stills' ? <span>One picture a second: video needs HTTPS or a newer browser</span> : null}
      </StatusBar>
      {dialog}
    </div>
  )
}
