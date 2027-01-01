import { readFileSync } from 'node:fs'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { SheetPage } from '@/components/ui/SheetNavigation'
import { DirectoryPicker } from './DirectoryPicker'
import { FolderNotice } from './FolderNotice'

vi.mock('@/lib/backend/folders', () => ({
  listSavedFolders: vi.fn().mockResolvedValue([]),
  upsertSavedFolder: vi.fn(),
  deleteSavedFolder: vi.fn(),
}))

describe('DirectoryPicker narrow layout', () => {
  it('allows the embedded page and picker to shrink below path width', () => {
    const html = renderToStaticMarkup(
      <SheetPage
        title="Working directory"
        dialogSemantics={false}
        contentClassName="overflow-hidden"
      >
        <DirectoryPicker
          presentation="embedded"
          value={null}
          onChange={vi.fn()}
          defaultDir={`/workspace/${'long-project-name'.repeat(20)}`}
        />
      </SheetPage>,
    )
    expect(html).toContain('flex min-h-0 min-w-0 flex-1 flex-col')
    expect(html).toContain(
      'min-h-0 min-w-0 flex-1 overscroll-contain overflow-hidden',
    )
    expect(html).toContain('flex h-full min-h-0 min-w-0 w-full flex-col')
    expect(html).toContain('overflow-x-hidden overflow-y-auto')
  })

  it('renders validation errors inside both scrollable list panels', () => {
    const source = readFileSync(
      new URL('./DirectoryPicker.tsx', import.meta.url),
      'utf8',
    )
    for (const view of ['projects', 'worktrees']) {
      const panel = source.split(`view === '${view}' ? (`).at(-1) ?? ''
      const beforeError = panel.split('{validationError}')[0]
      expect(panel).toContain('{validationError}')
      expect(beforeError).toContain('overflow-y-auto')
      expect(beforeError).not.toContain('</div>')
    }
    expect(source.match(/\{validationError\}/g)).toHaveLength(2)
    expect(source).not.toContain("view !== 'browse' && error")
  })

  it('keeps mobile scrolling inside the list and wraps long errors', () => {
    const source = readFileSync(
      new URL('./DirectoryPicker.tsx', import.meta.url),
      'utf8',
    )
    expect(
      source.match(/embedded \|\| mobileSheet \? 'min-h-0 flex-1'/g),
    ).toHaveLength(2)
    expect(source).toContain('h-[calc(100dvh-1.5rem)]')
    const refused = renderToStaticMarkup(
      <FolderNotice
        problem={{
          title: "Can't use this folder",
          path: `/srv/${'legacy-billing'.repeat(20)}`,
        }}
      />,
    )
    expect(refused).toContain('[overflow-wrap:anywhere]')
  })
})
