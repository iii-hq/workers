import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { ScopedExtension } from '@/lib/ui-loader'
import {
  getExtComposerControls,
  type RegisteredComposerControl,
  registerExtComposerControl,
} from '@/lib/ui-slots'
import type { ComposerControlProps } from '@/types/injectable-ui'
import { Composer } from './Composer'
import {
  ComposerPickerListContext,
  composerControlNodes,
} from './composer/worker-controls'

function control(
  id: string,
  placement?: RegisteredComposerControl['placement'],
): RegisteredComposerControl {
  return {
    id,
    placement,
    path: `${id}/page.js`,
    scope: id,
    render: ({ workingDir }: ComposerControlProps) => (
      <span data-control={id} data-dir={workingDir ?? ''} />
    ),
  }
}

function renderComposer(
  controls: { footer: ReactNode; project: ReactNode },
  showWorkingDir = true,
) {
  return renderToStaticMarkup(
    <Composer
      model={null}
      modelOptions={[]}
      permissionMode="manual"
      thinkingLevel="default"
      showWorkingDir={showWorkingDir}
      workingDir="/repo"
      onWorkingDirChange={vi.fn()}
      onModelChange={vi.fn()}
      onThinkingLevelChange={vi.fn()}
      onPermissionModeChange={vi.fn()}
      onSubmit={vi.fn()}
      composerControls={controls.footer}
      projectControls={controls.project}
    />,
  )
}

describe('composer controls placement', () => {
  it('keeps project controls beside the folder in the tray above the card', () => {
    const offs = [
      registerExtComposerControl(control('ide-worktree', 'project')),
      registerExtComposerControl(control('judge-provider')),
    ]
    const controls = composerControlNodes(getExtComposerControls(), {
      sessionId: 's1',
      isStreaming: false,
      metadata: {},
      setMetadata: vi.fn(),
      workingDir: '/repo',
    })
    for (const off of offs) off()

    const html = renderComposer(controls)
    // Wider panes: the folder and a project control (the branch) sit in the
    // tray, which comes after the card and is drawn on top of it (`order`); a
    // footer control (the judge) sits in the card's
    // toolbar, after attach, folding to its icon there (never into a menu).
    const tray = html.indexOf('composer-tray')
    const card = html.indexOf('composer-card')
    const desktop = html.indexOf('composer-desktop-toolbar')
    expect(tray).toBeGreaterThan(-1)
    expect(tray).toBeGreaterThan(card)
    expect(desktop).toBeGreaterThan(card)
    expect(html).not.toContain('composer-project-context')
    const above = html.slice(tray)
    const folder = above.indexOf(
      'aria-label="select folder, current folder: repo"',
    )
    const worktree = above.indexOf(
      'data-control="ide-worktree" data-dir="/repo"',
    )
    expect(folder).toBeGreaterThan(-1)
    expect(worktree).toBeGreaterThan(folder)
    expect(above).not.toContain('judge-provider')
    const toolbar = html.slice(desktop, tray)
    const attach = toolbar.indexOf('data-chat-options-trigger')
    expect(attach).toBeGreaterThan(-1)
    const judge = toolbar.indexOf('data-control="judge-provider"')
    expect(toolbar).toContain('data-fold="controls"')
    // Prevents: the controls' group shrinking under its own buttons, which
    // drew the harness picker over them in a narrow pane.
    const group = toolbar.match(/^[^>]*><div class="([^"]*)"/)?.[1] ?? ''
    expect(group.split(' ')).toContain('flex-1')
    expect(group.split(' ')).not.toContain('min-w-0')
    expect(judge).toBeGreaterThan(attach)
    expect(toolbar).not.toContain('>Options<')

    // No strip, no project controls.
    expect(renderComposer(controls, false)).not.toContain('ide-worktree')
  })
})

describe('an unlabeled composer control', () => {
  it('takes no row in the Options list when it renders nothing', () => {
    const scoped = (body: ReactNode) => () => (
      <ScopedExtension scope="iii-directory" path="iii-directory/page.js">
        {body}
      </ScopedExtension>
    )
    const controls = composerControlNodes(
      [
        { id: 'profile-options', render: scoped(null) },
        {
          id: 'judge-provider',
          label: 'Judge',
          render: scoped(<span data-control="judge" />),
        },
      ],
      {
        sessionId: 's1',
        isStreaming: false,
        metadata: {},
        setMetadata: vi.fn(),
      },
    )
    const html = renderToStaticMarkup(
      <ComposerPickerListContext.Provider value>
        {controls.footer}
      </ComposerPickerListContext.Provider>,
    ).replaceAll('&gt;', '>')
    expect(html).toMatch(
      /<span class="[^"]*\bcol-span-2\b[^"]*\bhas-\[>\[data-iii-ui\]:empty\]:hidden\b[^"]*"><div data-iii-ui="iii-directory" style="display:contents"><\/div><\/span>/,
    )
    expect(html).toContain('<span class="text-sm text-ink-faint">Judge</span>')
    expect(html).toContain('data-control="judge"')
  })
})

describe('an agent composer control', () => {
  it('sits beside the agent picker, or in the Options list when the chat has none', () => {
    const controls = [
      control('profile-options', 'agent'),
      control('judge-provider'),
    ]
    const props = {
      sessionId: 's1',
      isStreaming: false,
      metadata: {},
      setMetadata: vi.fn(),
    }
    const beside = composerControlNodes(controls, props)
    expect(beside.footer).toHaveLength(1)
    expect(renderToStaticMarkup(beside.agent)).toBe(
      '<span data-control="profile-options" data-dir=""></span>',
    )
    const alone = composerControlNodes(controls, props, false)
    expect(alone.agent).toEqual([])
    expect(alone.footer).toHaveLength(2)
  })
})
