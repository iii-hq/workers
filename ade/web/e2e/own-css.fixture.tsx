import { createRoot } from 'react-dom/client'
import { Message } from '../src/components/chat/Message'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { ConfirmDialog } from '../src/components/ui/ConfirmDialog'
import { applyOwnCss, checkOwnCss } from '../src/lib/own-css/own-css'
import type { Message as MessageType } from '../src/types/chat'
import '../src/components/chat/conversation-design.css'
import '../src/index.css'

const createdAt = Date.UTC(2026, 0, 1)
const never = async () => {}

const MESSAGES = [
  {
    id: 'u1',
    role: 'user',
    content: 'Clean up the scratch folder, please.',
    createdAt,
  },
  {
    id: 'a1',
    role: 'assistant',
    content:
      '## The plan\n\nI delete `/tmp/scratch` **for good** and keep [the notes](https://acme.example).\n\n- one\n- two',
    createdAt,
  },
  {
    id: 'f1',
    role: 'function-call',
    functionId: 'fs::delete',
    functionCallId: 'c1',
    sessionId: 's1',
    input: { path: '/tmp/scratch', recursive: true },
    pendingApproval: true,
    createdAt,
  },
  {
    id: 'a2',
    role: 'assistant',
    content: 'I wait for your answer.',
    createdAt,
  },
] as unknown as MessageType[]

function Page({ dialog }: { dialog: boolean }) {
  return (
    <TooltipProvider>
      {/* As the message list lays them out. */}
      <div className="conversation-transcript chat-message-stack mx-auto flex max-w-3xl flex-col gap-y-6 p-6">
        {/* A dialog alone: what shines through beside it is no part of it. */}
        {(dialog ? [] : MESSAGES).map((message) => (
          <div key={message.id} data-testid={message.id}>
            <Message message={message} onResolveApproval={never} />
          </div>
        ))}
      </div>
      <ConfirmDialog
        open={dialog}
        onOpenChange={() => {}}
        title="Delete the scratch folder?"
        description="This can't be undone."
        confirmLabel="Delete"
        tone="danger"
        onConfirm={() => {}}
      />
    </TooltipProvider>
  )
}

const root = createRoot(document.getElementById('root') as HTMLElement)

Object.assign(window, {
  showPage: (dialog: boolean) => root.render(<Page dialog={dialog} />),
  drawCss: (css: string) => applyOwnCss({ on: css !== '', css }),
  checkCss: (css: string) => checkOwnCss(css),
})
