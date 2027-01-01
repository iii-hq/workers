import { beforeEach, describe, expect, it, vi } from 'vitest'

const call = vi.fn()
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call }),
}))

import {
  attachMeshLanguage,
  languageOfPath,
  parseMeshLanguages,
} from './mesh-languages'

const row = {
  function_id: 'toy::editor',
  metadata: { language: { id: 'toy', name: 'Toy', extensions: ['.TOY'] } },
}

describe('languages of the mesh', () => {
  it('takes what a function says of its language, and nothing that is not one', () => {
    const languages = parseMeshLanguages({
      functions: [
        row,
        { function_id: 'state::get' },
        { function_id: 'a::b', metadata: { language: 'toy' } },
        { function_id: 'a::c', metadata: { language: { id: 'x' } } },
        {
          function_id: 'a::d',
          metadata: { language: { id: 'x y', extensions: ['.x'] } },
        },
      ],
    })
    expect(languages).toEqual([
      {
        functionId: 'toy::editor',
        id: 'toy',
        name: 'Toy',
        extensions: ['.toy'],
      },
    ])
    expect(languageOfPath(languages, '/w/src/Main.toy')?.id).toBe('toy')
    expect(languageOfPath(languages, '/w/toy')).toBeUndefined()
    expect(parseMeshLanguages(null)).toEqual([])
  })
})

/** As much of Monaco as the module uses. */
function fakeMonaco() {
  const providers: Record<string, unknown> = {}
  const provider = (name: string) => (_: string, value: unknown) => {
    providers[name] = value
  }
  const markers: { message: string; startLineNumber: number }[][] = []
  const monaco = {
    MarkerSeverity: { Error: 8 },
    Uri: { file: (path: string) => ({ scheme: 'file', path }) },
    editor: {
      registerEditorOpener: () => ({ dispose() {} }),
      setModelLanguage: vi.fn(),
      setModelMarkers: (_: unknown, __: string, all: never[]) =>
        markers.push(all),
    },
    languages: {
      CompletionItemKind: { Function: 1, Variable: 4 },
      register: vi.fn(),
      setMonarchTokensProvider: vi.fn(),
      setLanguageConfiguration: vi.fn(),
      registerCompletionItemProvider: provider('complete'),
      registerHoverProvider: provider('hover'),
      registerDefinitionProvider: provider('definition'),
      registerReferenceProvider: provider('references'),
      registerRenameProvider: provider('rename'),
      registerDocumentFormattingEditProvider: provider('format'),
    },
  }
  return { monaco, providers, markers }
}

describe('a file of such a language', () => {
  let text = 'fn a() { b }'
  let changed: () => void = () => {}
  const model = {
    uri: { path: 'inmemory://1' },
    getValue: () => text,
    getVersionId: () => 1,
    isDisposed: () => false,
    getWordUntilPosition: () => ({ startColumn: 10, endColumn: 11 }),
    onDidChangeContent: (f: () => void) => {
      changed = f
      return { dispose() {} }
    },
  }
  const editor = { getModel: () => model }

  beforeEach(() => {
    call.mockReset()
  })

  it('has colours, problems and completion from the worker', async () => {
    call.mockImplementation(async (id: string, a: { do?: string }) => {
      if (id === 'engine::functions::list') return { functions: [row] }
      if (a.do === 'colors') return { monarch: { tokenizer: { root: [] } } }
      if (a.do === 'complete')
        return { items: [{ label: 'b', kind: 'function' }] }
      return {
        problems: [
          {
            path: '/w/src/a.toy',
            line: 1,
            column: 10,
            end: 11,
            message: 'there is no `b`',
            fix: 'declare it',
          },
          { path: '/w/src/c.toy', line: 1, column: 1, end: 2, message: 'no' },
        ],
      }
    })
    const { monaco, providers, markers } = fakeMonaco()
    const attached = await attachMeshLanguage(
      monaco as never,
      editor as never,
      '/w/src/a.toy',
    )
    expect(attached).not.toBeNull()
    await vi.waitFor(() => expect(markers).toHaveLength(1))
    expect(markers[0]).toMatchObject([
      {
        startLineNumber: 1,
        startColumn: 10,
        message: 'there is no `b`\ndeclare it',
      },
    ])
    expect(monaco.editor.setModelLanguage).toHaveBeenCalledWith(model, 'toy')

    const complete = providers.complete as {
      provideCompletionItems(m: unknown, p: unknown): Promise<unknown>
    }
    expect(
      await complete.provideCompletionItems(model, {
        lineNumber: 1,
        column: 11,
      }),
    ).toMatchObject({ suggestions: [{ label: 'b', kind: 1 }] })
    expect(call).toHaveBeenLastCalledWith(
      'toy::editor',
      { do: 'complete', path: '/w/src/a.toy', text, line: 1, column: 11 },
      expect.anything(),
    )

    text = 'fn a() { c }'
    changed()
    await vi.waitFor(() => expect(markers).toHaveLength(2))
    attached?.dispose()
    expect(markers.at(-1)).toEqual([])
  })

  it('stays as it is when no worker has its language', async () => {
    call.mockResolvedValue({ functions: [] })
    const { monaco } = fakeMonaco()
    expect(
      await attachMeshLanguage(monaco as never, editor as never, '/w/a.py'),
    ).toBeNull()
    expect(monaco.editor.setModelLanguage).not.toHaveBeenCalled()
  })
})
