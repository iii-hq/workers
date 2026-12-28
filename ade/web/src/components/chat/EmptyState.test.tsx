// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { hoverTitle } from '@/lib/keybindings/registry'
import { saveNewChatMode } from '@/lib/new-chat-mode'
import { EmptyState, type EmptyStateProps } from './EmptyState'

// The picker reads the folders when it mounts; nothing may still be on its
// way when the test is over.
vi.mock('@/lib/backend/folders', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  listSavedFolders: async () => [],
}))
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

describe('EmptyState', () => {
  const shown = (props: Partial<EmptyStateProps>) =>
    renderToStaticMarkup(
      <TooltipProvider>
        <EmptyState variant="ready" {...props} />
      </TooltipProvider>,
    )

  it('asks about the project, whose name opens the picker', () => {
    const html = shown({
      workingDir: '/workspace/shop',
      onWorkingDirChange: () => {},
    })
    expect(html).toContain('What should we build in')
    expect(html).toContain('What should we build?')
    expect(html).toMatch(/<button[^>]*aria-label="shop"/)
  })

  it('names the project without a picker while folders cannot be listed', () => {
    const html = shown({ workingDir: '/workspace/shop' })
    expect(html).toContain('>shop<')
    expect(html).not.toContain('<button')
  })

  it('asks something else without a project, and still offers one', () => {
    const html = shown({
      workingDir: null,
      onWorkingDirChange: () => {},
      workingDirNoProject: { selected: true, onSelect: () => {} },
    })
    expect(html).toContain('What should we work on?')
    expect(html).toContain('No project')
    expect(html).not.toContain('What should we build')
  })

  it('says nothing about a missing project while its folder is looked up', () => {
    const html = shown({ workingDir: null, workingDirPending: true })
    expect(html).toContain('What should we build?')
    expect(html).not.toContain('What should we work on?')
    expect(html).not.toContain('or start without')
  })

  it('asks nothing in a chat that only happens to be empty', () => {
    const html = shown({ workingDir: '/workspace/shop', welcome: false })
    expect(html).toContain('No messages yet.')
    expect(html).not.toContain('What should we')
  })

  it('starts without a project in one click, and the focus goes to the picker', async () => {
    const host = document.createElement('div')
    document.body.append(host)
    const root = createRoot(host)
    const onSelect = vi.fn()
    await act(async () =>
      root.render(
        <TooltipProvider>
          <EmptyState
            variant="ready"
            workingDir="/workspace/shop"
            onWorkingDirChange={() => {}}
            workingDirNoProject={{ selected: false, onSelect }}
          />
        </TooltipProvider>,
      ),
    )
    const [picker, without] = host.querySelectorAll('button')
    expect(without.textContent).toBe('or start without a project')
    expect(without.title).toBe(
      hoverTitle('Start without a project', 'chat.newWithoutProject'),
    )
    expect(without.title).toMatch(/\(.+\)$/)
    // There the key opens the quick dialog and leaves this chat alone.
    await act(async () => saveNewChatMode('dialog'))
    expect(without.title).toBe('')
    await act(async () => saveNewChatMode('page'))
    await act(async () => without.click())
    expect(onSelect).toHaveBeenCalledOnce()
    expect(document.activeElement).toBe(picker)
    await act(async () => root.unmount())
    host.remove()
  })

  it('keeps the picker, and the focus on it, when the project changes', async () => {
    const host = document.createElement('div')
    document.body.append(host)
    const root = createRoot(host)
    const draw = (workingDir: string | null) =>
      act(async () =>
        root.render(
          <TooltipProvider>
            <EmptyState
              variant="ready"
              workingDir={workingDir}
              onWorkingDirChange={() => {}}
            />
          </TooltipProvider>,
        ),
      )
    await draw(null)
    const button = host.querySelector('button')
    button?.focus()
    await draw('/workspace/shop')
    expect(host.querySelector('button')).toBe(button)
    expect(document.activeElement).toBe(button)
    await act(async () => root.unmount())
    host.remove()
  })

  it('keeps provider setup available when there is no model', () => {
    const html = renderToStaticMarkup(<EmptyState variant="no-provider" />)
    expect(html).toContain('Connect a model')
    expect(html).toContain('Set up a model')
    expect(html).not.toContain('What should we')
  })

  it('offers a start and an update for a harness that is declared but stopped', () => {
    const html = renderToStaticMarkup(<EmptyState variant="harness-stopped" />)
    expect(html).toContain('Start the harness worker')
    expect(html).toContain('Start harness')
    expect(html).toContain('Update and start harness')
    expect(html).toContain('compose::up container=harness')
    expect(html).not.toContain('Add harness')
  })

  it('names the compose action its console runs or failed', () => {
    const starting = renderToStaticMarkup(
      <EmptyState variant="installing" action="start" />,
    )
    expect(starting).toContain('Starting harness…')
    expect(starting).toContain('compose::up container=harness')
    expect(starting).not.toContain('Installing harness')

    const updateFailed = renderToStaticMarkup(
      <EmptyState variant="install-failed" action="update" />,
    )
    expect(updateFailed).toContain('Harness update failed')
    expect(updateFailed).toContain('Retry update')
    expect(updateFailed).toContain('compose::update worker=harness')

    // The default action is still the add.
    const adding = renderToStaticMarkup(<EmptyState variant="installing" />)
    expect(adding).toContain('Installing harness…')
    expect(adding).toContain('compose::add worker=harness')
  })
})
