// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest'
import { editorLabel, editorUrl } from './editor-links'
import {
  loadOwnEditor,
  OWN_EDITOR_KEY,
  saveOwnEditor,
  templateProblem,
} from './own-editor'
import { loadPreferredEditor, savePreferredEditor } from './preferred-editor'

beforeEach(() => localStorage.clear())
const own = (template: string) => saveOwnEditor({ name: 'Mine', template })

describe('the link of an editor of one’s own', () => {
  it('takes a program’s scheme with a place for the path', () => {
    for (const template of [
      'vscode-insiders://file{path}:{line}',
      'idea://open?file={path}&line={line}',
      'mine:{path}',
    ])
      expect(templateProblem(template), template).toBeNull()
  })

  it('refuses pages, scripts, files and system tools', () => {
    for (const template of [
      'javascript:alert({path})',
      'JavaScript:{path}',
      'java\tscript:{path}',
      'data:text/html,{path}',
      'https://example.com{path}',
      'file://{path}',
      'ms-msdt:{path}',
      'search-ms:query={path}',
      'view-source:{path}',
      'microsoft-edge:https://example.com{path}',
      'googlechrome://example.com{path}',
      'web+x:{path}',
      'applescript:{path}',
      'smb://box{path}',
      'mine:/{path}',
      '{path}://x',
      '//file{path}',
      '{path}',
    ])
      expect(templateProblem(template), template).not.toBeNull()
  })

  it('says what else is wrong', () => {
    expect(templateProblem('mine://open')).toContain('{path}')
    expect(templateProblem('mine://open{path}{column}')).toContain('{column}')
    expect(templateProblem('mine://open{path}{')).not.toBeNull()
    expect(templateProblem('mine://o pen{path}')).toContain('spaces')
  })
})

describe('opening in it', () => {
  const file = { path: '/w/a b#1.ts', kind: 'file', line: 7 } as const

  it('fills in the place, encoded for where it stands', () => {
    own('mine://file{path}:{line}')
    expect(editorUrl('own', file)).toBe('mine://file/w/a%20b%231.ts:7')
    expect(editorUrl('own', { path: '/w', kind: 'folder' })).toBe(
      'mine://file/w',
    )
    own('mine://open?file={path}&line={line}')
    expect(editorUrl('own', file)).toBe(
      'mine://open?file=%2Fw%2Fa%20b%231.ts&line=7',
    )
  })

  it('reaches another machine only when the link has a place for it', () => {
    const ssh = { host: 'build-box', user: 'ada' }
    own('mine://ssh/{host}{path}')
    expect(editorUrl('own', file, ssh)).toBe(
      'mine://ssh/ada@build-box/w/a%20b%231.ts',
    )
    own('mine://vscode-remote/ssh-remote+{host}{path}:{line}')
    // The form VS Code's kind reads, as in the links for VS Code itself.
    expect(editorUrl('own', file, { ...ssh, port: 2222 })).toMatch(
      /ssh-remote\+7b[\da-f]+\/w\/a%20b%231\.ts:7$/,
    )
    expect(editorUrl('own', { path: '/w', kind: 'folder' }, ssh)).toBe(
      'mine://vscode-remote/ssh-remote+ada%40build-box/w',
    )
    own('mine://file{path}')
    expect(() => editorUrl('own', file, ssh)).toThrow('{host}')
  })

  it('is a choice only while it is there and right', () => {
    savePreferredEditor('own')
    expect(loadPreferredEditor()).toBe('vscode')
    own('mine://file{path}')
    expect(loadPreferredEditor()).toBe('own')
    expect(editorLabel('own')).toBe('Mine')
    // Whatever is written there later is checked again.
    localStorage.setItem(
      OWN_EDITOR_KEY,
      JSON.stringify({ name: 'Mine', template: 'javascript:{path}' }),
    )
    expect(loadOwnEditor()).toBeNull()
    expect(loadPreferredEditor()).toBe('vscode')
  })
})
