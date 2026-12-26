import { describe, expect, it } from 'vitest'
import {
  EDITORS,
  type EditorId,
  editorUrl,
  isOpenablePath,
} from './editor-links'

const file = (id: EditorId, path: string, line?: number) =>
  editorUrl(id, { path, kind: 'file', line })
const folder = (id: EditorId, path: string) =>
  editorUrl(id, { path, kind: 'folder' })

describe('editorUrl, a file on this computer', () => {
  it('builds the three schemes around the same file path', () => {
    const path = '/home/anderson/project/mod.rs'
    expect(file('cursor', path)).toBe(
      'cursor://file/home/anderson/project/mod.rs',
    )
    expect(file('vscode', path)).toBe(
      'vscode://file/home/anderson/project/mod.rs',
    )
    expect(file('zed', path)).toBe('zed://file/home/anderson/project/mod.rs')
  })

  it('appends a positive integer line anchor', () => {
    expect(file('cursor', '/a/b.ts', 42)).toBe('cursor://file/a/b.ts:42')
  })

  it('omits non-positive or fractional line anchors', () => {
    for (const line of [0, -3, 1.5]) {
      expect(file('cursor', '/a/b.ts', line)).toBe('cursor://file/a/b.ts')
    }
  })

  it('percent-encodes spaces while preserving slashes', () => {
    expect(file('zed', '/tmp/my file.txt', 3)).toBe(
      'zed://file/tmp/my%20file.txt:3',
    )
  })

  it('percent-encodes URL delimiters (# and ?) in filenames', () => {
    expect(file('cursor', '/tmp/notes#1.md')).toBe(
      'cursor://file/tmp/notes%231.md',
    )
    expect(file('vscode', '/tmp/what?.ts', 7)).toBe(
      'vscode://file/tmp/what%3F.ts:7',
    )
  })

  it('writes a Windows path the way a URL does', () => {
    expect(file('vscode', 'C:\\work\\a.ts', 2)).toBe(
      'vscode://file/C%3A/work/a.ts:2',
    )
  })
})

describe('editorUrl, a folder on this computer', () => {
  it('asks VS Code and Cursor for a window of its own', () => {
    expect(folder('vscode', '/work/orchard')).toBe(
      'vscode://file/work/orchard?windowId=_blank',
    )
    expect(folder('cursor', '/work/my orchard')).toBe(
      'cursor://file/work/my%20orchard?windowId=_blank',
    )
  })

  it('gives Zed the bare path: it knows no windowId', () => {
    expect(folder('zed', '/work/orchard')).toBe('zed://file/work/orchard')
  })
})

/** A URL parser drops these with the segment before them, which over SSH is
 * the host; two slashes in front are a network share on Windows. */
const MISLEADING = [
  '/../evil/w',
  '/../ssh-remote+evil/w',
  '/work/../../evil/w',
  '/work/./orchard',
  '/work/..',
  '/.',
  '/work/..\\..\\evil',
  'C:\\..\\evil',
  'C:/work/../evil',
  '//evil/share',
  '/\\evil\\share',
]

describe('isOpenablePath', () => {
  it('takes absolute POSIX and Windows paths, nothing relative', () => {
    for (const path of ['/', '/work', '/work/', 'C:\\work', 'C:/work']) {
      expect(isOpenablePath(path), path).toBe(true)
    }
    for (const path of ['src/a.ts', '~/work', 'C:work', '']) {
      expect(isOpenablePath(path), path).toBe(false)
    }
  })

  it('takes dots that are part of a name', () => {
    for (const path of ['/work/.config', '/work/a..b', '/work/...', '/..a']) {
      expect(isOpenablePath(path), path).toBe(true)
    }
  })

  it('refuses a path that a link would read as another one', () => {
    for (const path of MISLEADING) {
      expect(isOpenablePath(path), path).toBe(false)
    }
  })
})

describe('editorUrl, a path that would name something else', () => {
  it('builds no link for any editor, file or folder', () => {
    for (const { id } of EDITORS) {
      for (const path of [...MISLEADING, 'src/a.ts']) {
        expect(() => file(id, path, 3), `${id} ${path}`).toThrow()
        expect(() => folder(id, path), `${id} ${path}`).toThrow()
      }
    }
  })
})

it('EDITORS ids are unique and cover the EditorId union', () => {
  expect(EDITORS.map((e) => e.id).sort()).toEqual(['cursor', 'vscode', 'zed'])
})
