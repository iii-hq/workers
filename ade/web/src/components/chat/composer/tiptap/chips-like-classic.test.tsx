// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { LexicalShell } from '../../LexicalShell'
import { $fillComposerMarkdown } from '../../lexical/composer-markdown'
import { DraftEditor } from './DraftEditor'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => new Promise(() => {}),
}))

const PILLS =
  '[data-function-id], [data-file-path], [data-slash-command], [data-worker-mention]'

const IDS = ['functionId', 'filePath', 'slashCommand', 'workerMention']

/** The pills a composer draws for a loaded draft, in order: what and which. */
async function pills(composer: ReactNode): Promise<string[]> {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(async () =>
    root.render(<TooltipProvider>{composer}</TooltipProvider>),
  )
  const drawn = [...host.querySelectorAll<HTMLElement>(PILLS)].map((pill) =>
    [
      ...IDS.map((id) => id in pill.dataset && `${id}=${pill.dataset[id]}`),
      pill.textContent,
    ]
      .filter(Boolean)
      .join(' '),
  )
  await act(async () => root.unmount())
  host.remove()
  return drawn
}

const classicPills = (draft: string) =>
  pills(
    <LexicalShell
      onChange={() => {}}
      onSubmit={() => {}}
      clearToken={0}
      initialContent={() => $fillComposerMarkdown(draft)}
    />,
  )

const richPills = (draft: string) =>
  pills(
    <DraftEditor
      ref={null}
      initialText={draft}
      initialChips={[]}
      placeholder=""
      ariaLabel="draft"
      disabled={false}
      autoFocus={false}
      chips={{ attachments: [] }}
      keys={{
        sendKey: 'enter',
        submit: () => {},
        menu: () => false,
        history: () => false,
      }}
      onChange={() => {}}
      onPaste={() => false}
      onCopy={() => {}}
    />,
  )

// Every way a draft can hold a token, or something that only looks like one.
it.each([
  'see @fn(engine::echo) and #file(src/a b.ts:3-9)',
  '/skill:coder/index do it',
  'end with /skill:review',
  '@kanban(id="AB-12") @session(id="c\\"1")',
  '@fn(a::b)@fn(c::d)#file(x)',
  '(@fn(a::b))',
  '`@fn(a::b)` and `#file(a.ts)`',
  'either/skill:x or me@kanban(id="1")',
  '@fn(has space) #file()',
  '@file(id="x") @fn(id="x")',
  '#file(\n- one\n- two)',
  '#file(\n@fn(a::b)',
  '- one #file(a.ts)\n  - two @fn(a::b)',
  '**#file(a.ts)** and _@fn(a::b)_',
  '```\n@fn(a::b)\n```\n@fn(c::d)',
  '~~~\n@fn(a::b)',
  'type `#file(` to add #file(b.ts)',
  '`x` @fn(a::b) `@fn(c::d)` @fn(e::f)',
  '#file( )',
  '\\` @fn(a::b) \\`',
  '#file(a.ts) #file(#file(#file(',
])('draws the chips the classic composer draws: %j', async (draft) => {
  expect(await richPills(draft)).toEqual(await classicPills(draft))
})
