// As in main.tsx: this page has no https either.
import '../src/lib/crypto-polyfill'
import { createRoot } from 'react-dom/client'
import { Message } from '../src/components/chat/Message'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { repaintTheme } from '../src/hooks/use-theme'
import { startAppearance, writeAppearance } from '../src/lib/appearance-prefs'
import { startChatPicture } from '../src/lib/chat-picture/chat-picture'
import {
  forgetPicture,
  keepPicture,
  loadPicture,
  readPicture,
} from '../src/lib/chat-picture/picture-file'
import type { Message as MessageType } from '../src/types/chat'
import '../src/components/chat/conversation-design.css'
import '../src/index.css'

const createdAt = Date.UTC(2026, 0, 1)
const never = async () => {}

const MESSAGES = [
  {
    id: 'a1',
    role: 'assistant',
    content: '## The plan\n\nI delete `/tmp/scratch` and keep the notes.',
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
] as unknown as MessageType[]

startAppearance(repaintTheme)
startChatPicture()

createRoot(document.getElementById('root') as HTMLElement).render(
  <TooltipProvider>
    {/* As the message list lays them out. */}
    <div className="chat-picture-ground relative flex h-screen">
      <section className="conversation-transcript min-w-0 flex-1 p-6">
        <div className="chat-message-stack mx-auto flex flex-col gap-y-6">
          {MESSAGES.map((message) => (
            <div key={message.id} data-testid={message.id}>
              <Message message={message} onResolveApproval={never} />
            </div>
          ))}
        </div>
      </section>
    </div>
  </TooltipProvider>,
)

Object.assign(window, {
  /** As the settings do it; gives back one sentence when it doesn't work. */
  choose: async (file: File) => {
    const picture = await readPicture(file)
    if (typeof picture === 'string') return picture
    await keepPicture(picture)
    writeAppearance({ chatPicture: picture.id })
    const kept = await loadPicture(picture.id)
    return kept && { type: kept.blob.type, bytes: await kept.blob.text() }
  },
  remove: async () => {
    writeAppearance({ chatPicture: null })
    await forgetPicture()
  },
  darker: () => {
    localStorage.setItem('iii-theme', 'dark')
    document.documentElement.dataset.theme = 'dark'
    repaintTheme()
  },
})
