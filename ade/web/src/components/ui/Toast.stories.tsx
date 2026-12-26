import type { Meta, StoryObj } from '@storybook/react-vite'
import { Button } from './Button'
import { stackedToast, ToastProvider, toastManager } from './Toast'
import type { StackedToastOptions } from './toast-helpers'

const LONG_ERROR =
  "fatal: unable to access 'https://git.example.com/notes.git/': Could not resolve host: git.example.com. The address may have a typo, the server may be down, or this machine may be offline. Check the address and the connection, then try again."

const again = { children: 'Try again' }

const MESSAGES: Record<string, StackedToastOptions> = {
  Success: {
    type: 'success',
    title: 'Cloned notes',
    description: '~/projects/notes',
    actionProps: { children: 'Open project' },
  },
  Info: { type: 'info', title: 'Stopped cloning notes' },
  Warning: {
    type: 'warning',
    title: 'Two files were left out',
    timeout: 0,
    data: { expandableContent: 'photo.raw, video.mov' },
  },
  Error: {
    type: 'error',
    title: 'Cloning notes failed',
    description: 'The disk is full.',
    timeout: 0,
    actionProps: again,
  },
  'Long error': {
    type: 'error',
    title: 'Cloning notes failed',
    description: LONG_ERROR,
    timeout: 0,
    actionProps: again,
    data: { secondaryActionProps: { children: 'Remove' } },
  },
}

/** One message from start to end: its progress, "Stop", and the result. */
function clone() {
  let percent = 0
  const progress = () =>
    stackedToast({
      type: 'loading',
      title: 'Cloning notes',
      description: `Receiving objects, ${percent}%`,
      timeout: 0,
      actionProps: {
        children: 'Stop',
        onClick: () => {
          window.clearInterval(timer)
          toastManager.update(id, stackedToast(MESSAGES.Info))
        },
      },
    })
  const timer = window.setInterval(() => {
    percent += 10
    if (percent < 100) return toastManager.update(id, progress())
    window.clearInterval(timer)
    toastManager.update(id, stackedToast(MESSAGES.Success))
  }, 400)
  const id = toastManager.add(progress())
}

function Demo() {
  return (
    <ToastProvider>
      <div className="flex flex-wrap gap-2">
        <Button variant="pill" size="sm" onClick={clone}>
          Progress
        </Button>
        {Object.entries(MESSAGES).map(([name, message]) => (
          <Button
            key={name}
            variant="pill"
            size="sm"
            onClick={() => toastManager.add(stackedToast(message))}
          >
            {name}
          </Button>
        ))}
      </div>
    </ToastProvider>
  )
}

const meta = {
  title: 'UI/Toast',
  component: Demo,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof Demo>

export default meta
type Story = StoryObj<typeof meta>

/** Each button adds one: several lie as a stack that opens under the pointer. */
export const AllKinds: Story = {}
