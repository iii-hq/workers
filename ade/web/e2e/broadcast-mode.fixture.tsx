import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { PrivateText } from '../src/components/ui/PrivateText'
import { installBroadcastMode } from '../src/lib/broadcast/install'
import { saveBroadcastWords, setBroadcasting } from '../src/lib/broadcast/store'
import { Markdown } from '../src/lib/markdown'
import '../src/components/chat/conversation-design.css'
import '../src/index.css'

installBroadcastMode()

const root = createRoot(document.getElementById('root') as HTMLElement)

Object.assign(window, {
  broadcast: setBroadcasting,
  words: saveBroadcastWords,
  /** One reply with `text` in it, a field, a covered detail, a picture, a
   *  terminal and a page inside a shadow root. */
  show: (text: string) => {
    root.render(
      <TooltipProvider>
        <div className="chat-prose flex flex-col gap-4 p-6">
          <div data-testid="reply">
            <Markdown key={text}>{text}</Markdown>
          </div>
          <textarea
            key={`field ${text}`}
            data-testid="field"
            className="w-96 font-mono"
            title={text}
            defaultValue={text}
          />
          <div data-testid="detail">
            <PrivateText value="ana.lopez@example.com" what="email" />
          </div>
          <canvas data-testid="picture" width={40} height={40} />
          <div className="xterm-screen" data-testid="terminal">
            {text}
            <textarea aria-label="terminal keys" />
          </div>
          <svg data-testid="drawing" width={400} height={20} role="img">
            <title>{text}</title>
            <text y={15} className="fill-ink" fontFamily="monospace">
              {text}
            </text>
          </svg>
          <select data-testid="choice" aria-label="choice">
            <option>{text}</option>
          </select>
          <input
            data-testid="hint"
            className="w-96 font-mono"
            placeholder={text}
          />
          <input
            key={`secret ${text}`}
            data-testid="secret"
            aria-label="secret"
            type="password"
            className="w-96 font-mono"
            defaultValue={text}
          />
          <textarea
            key={`shown ${text}`}
            data-testid="shown-secret"
            aria-label="shown secret"
            data-broadcast-field=""
            className="w-96 font-mono"
            defaultValue={text}
          />
          <div data-testid="shadow" />
        </div>
      </TooltipProvider>,
    )
  },
  shadow: (html: string) => {
    const host = document.querySelector('[data-testid="shadow"]')
    const inner = host?.shadowRoot ?? host?.attachShadow({ mode: 'open' })
    if (inner) inner.innerHTML = html
  },
})
