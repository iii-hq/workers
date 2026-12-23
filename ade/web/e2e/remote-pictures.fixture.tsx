import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { Markdown } from '../src/lib/markdown'
import '../src/components/chat/conversation-design.css'
import '../src/index.css'

const root = createRoot(document.getElementById('root') as HTMLElement)

/** Draws one reply; the spec calls it with the text a stranger got into it. */
Object.assign(window, {
  showReply: (text: string) =>
    root.render(
      <TooltipProvider>
        <div className="chat-prose p-6">
          <Markdown key={text}>{text}</Markdown>
        </div>
      </TooltipProvider>,
    ),
})
