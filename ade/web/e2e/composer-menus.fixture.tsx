import { StrictMode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { RichComposerFromProps } from '../src/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'
import type { PullRequestHit } from '../src/lib/pull-request-search'

const nothing = () => {}

const pull = (
  number: number,
  title: string,
  state: PullRequestHit['state'] = 'open',
): PullRequestHit => ({
  number,
  title,
  url: `https://github.com/acme/shop/pull/${number}`,
  state,
  author: 'octocat',
})
const pulls = {
  list: async () => [
    pull(120, 'Fix the login page on small phones'),
    pull(118, 'A cart that remembers what was in it', 'draft'),
  ],
  find: async (number: number) =>
    number === 7 ? pull(7, 'The first page', 'merged') : null,
}
const searchFiles = async (query: string) =>
  ['src/login.ts', 'docs/login-page.md', 'docs/Opening hours.md']
    .filter((path) => path.includes(query))
    .map((path) => ({ path, kind: 'file' as const }))

function Page() {
  const [sent, setSent] = useState<{ text: string } | null>(null)
  return (
    <TooltipProvider>
      <main className="mx-auto flex h-dvh max-w-[46rem] flex-col justify-end gap-3 p-3">
        <output data-sent="" className="text-sm break-words text-ink-faint">
          {sent?.text}
        </output>
        <RichComposerFromProps
          model="acme::model-1"
          modelOptions={[{ id: 'acme::model-1', label: 'Acme model 1' }]}
          permissionMode="manual"
          thinkingLevel="default"
          autoFocus
          onModelChange={nothing}
          onThinkingLevelChange={nothing}
          onPermissionModeChange={nothing}
          onSubmit={setSent}
          searchFiles={searchFiles}
          searchPullRequests={pulls}
        />
      </main>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <Page />
  </StrictMode>,
)
