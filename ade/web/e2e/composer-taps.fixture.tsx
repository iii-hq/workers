import { Star } from '@iii-workers/icons'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Composer } from '../src/components/chat/Composer'
import { Button } from '../src/components/shadcn/button'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'

const noop = () => {}
const MODEL = 'anthropic::claude-sonnet-5-6'

/** A phone's composer; what it sent, and how often a worker's button was pressed. */
function Chat() {
  const [sent, setSent] = useState<string[]>([])
  const [presses, setPresses] = useState(0)
  return (
    <div
      className="conversation-surface flex h-dvh flex-col justify-end p-3"
      data-chat-session-id="chat"
    >
      <output data-testid="sent">{sent.join('|')}</output>
      <output data-testid="presses">{presses}</output>
      <Composer
        model={MODEL}
        modelOptions={[{ id: MODEL, label: 'Claude Sonnet 5.6' }]}
        permissionMode="manual"
        thinkingLevel="default"
        composerActions={
          <Button
            variant="quiet"
            size="icon"
            aria-label="Press me"
            onClick={() => setPresses((n) => n + 1)}
          >
            <Star aria-hidden />
          </Button>
        }
        onModelChange={noop}
        onThinkingLevelChange={noop}
        onPermissionModeChange={noop}
        onSubmit={({ text }) => setSent((all) => [...all, text])}
      />
    </div>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <TooltipProvider>
    <Chat />
  </TooltipProvider>,
)
