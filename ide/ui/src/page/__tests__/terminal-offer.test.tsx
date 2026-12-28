import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { ShellLauncher } from '../ShellLauncher'
import { openInTerminalItems } from '../terminal-offer'

// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => ({ DirectoryPicker: () => null, Wordmark: () => null }))

const launcher = (onOpenTerminal?: () => void) => {
  const props: ComponentProps<typeof ShellLauncher> = {
    root: '/repo', pendingRoot: null, defaultRoot: null, rootError: null, onChangeRoot: vi.fn(),
    git: null, turns: [], hasSession: false, turnRunning: false, recent: [],
    onOpenFile: vi.fn(), onQuickOpen: vi.fn(), onSearch: vi.fn(), onOpenChanges: vi.fn(),
    onOpenGit: vi.fn(), onOpenTimeline: vi.fn(), onOpenFiles: vi.fn(), onOpenTerminal,
  }
  return renderToStaticMarkup(<ShellLauncher {...props} />)
}

describe('a page that offers no terminal', () => {
  it('has no terminal among the empty page’s rows', () => {
    expect(launcher(vi.fn())).toContain('>Terminal<')
    expect(launcher()).not.toContain('Terminal')
    expect(launcher()).toContain('>Timeline<')
  })

  it('has no "Open in terminal" in a folder’s menu', () => {
    const open = vi.fn()
    const [item] = openInTerminalItems(open, 'src')
    if (item?.type === 'separator' || !item || !('onSelect' in item)) throw new Error('no row')
    item.onSelect()
    expect(open).toHaveBeenCalledWith('src')
    expect(openInTerminalItems(undefined, 'src')).toEqual([])
  })
})
