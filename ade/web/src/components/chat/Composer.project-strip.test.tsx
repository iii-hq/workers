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
import {
  Composer,
  ComposerPickerListContext,
  composerControlNodes,
} from './Composer'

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
  it('keeps project controls beside the folder inside the composer', () => {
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
    const card = html.indexOf('composer-card')
    const context = html.indexOf('composer-project-context')
    const toolbar = html.indexOf('composer-mobile-toolbar')
    expect(context).toBeGreaterThan(card)
    const project = html.slice(context, toolbar)
    expect(project).toContain('data-control="ide-worktree" data-dir="/repo"')
    expect(project).not.toContain('judge-provider')
    // A footer control sits in the toolbar row itself, beside the model
    // (it folds to its icon there, never into a menu); never in the strip.
    const desktop = html.slice(html.indexOf('composer-desktop-toolbar'))
    expect(desktop).toContain('data-fold="controls"')
    expect(desktop).toContain('data-control="judge-provider"')
    expect(desktop).not.toContain('>Options<')
    const folder = project.indexOf(
      'aria-label="select folder, current folder: repo"',
    )
    const worktree = project.indexOf('data-control="ide-worktree"')
    expect(folder).toBeGreaterThan(-1)
    expect(worktree).toBeGreaterThan(folder)
    expect(project.indexOf('collapse composer')).toBeGreaterThan(worktree)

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
