// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

vi.mock('@/components/projects/ProjectMenu', () => ({
  ProjectMenu: ({ onNewConversation }: { onNewConversation: () => void }) => (
    <button type="button" data-new-in-project onClick={onNewConversation} />
  ),
}))
vi.mock('@/lib/backend/folders', () => ({
  recentFolderPaths: () => ['/w/app/src', '/w/web-docs', '/w/web'],
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ConversationSidebar } from './ConversationSidebar'

it("starts a project's new chat in the folder used last in it", async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const onCreateInProject = vi.fn()
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ConversationSidebar
          conversations={[]}
          activeId={null}
          onSelect={vi.fn()}
          onRename={vi.fn()}
          onRemove={vi.fn()}
          onNewProject={vi.fn()}
          onCreateInProject={onCreateInProject}
          chatProjects={[
            {
              id: 'web',
              name: 'web',
              color: 'teal',
              folders: ['/w/web', '/w/web-docs'],
              created_at_ms: 0,
              updated_at_ms: 0,
            },
            {
              id: 'app',
              name: 'app',
              color: 'rose',
              folders: ['/w/app'],
              created_at_ms: 0,
              updated_at_ms: 0,
            },
          ]}
        />
      </TooltipProvider>,
    ),
  )
  await act(async () =>
    host
      .querySelector<HTMLElement>(
        '[data-chat-project="web"] [data-new-in-project]',
      )
      ?.click(),
  )
  expect(onCreateInProject).toHaveBeenLastCalledWith('/w/web-docs', true)
  // The plus of a project with one folder, too.
  await act(async () =>
    host
      .querySelector<HTMLElement>('[aria-label="New conversation in app"]')
      ?.click(),
  )
  expect(onCreateInProject).toHaveBeenLastCalledWith('/w/app/src', true)
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
