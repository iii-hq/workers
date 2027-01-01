/** The engine of `add-project-test-world.tsx`. It imports nothing that calls one. */
import type { ChatProject } from '@/lib/backend/projects'

export const project = (
  id: string,
  folder: string,
  more: Partial<ChatProject> = {},
): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders: [folder],
  created_at_ms: 1,
  updated_at_ms: 1,
  ...more,
})

const FOLDERS: Record<string, string[]> = {
  '/home/ada': ['code', 'music', '.config'],
  '/home/ada/code': ['web', 'website', 'api'],
  '/home/ada/code/web': [],
  '/home/ada/code/api': [],
}

/** Every call, and what answers it. Tests put their own in. */
export const engine = {
  calls: [] as [string, Record<string, unknown>][],
  answers: {} as Record<string, (payload: never) => unknown>,
  folders: { ...FOLDERS },
}

export const refusal = (code: string, message: string, more: object = {}) => ({
  code: 'invocation_failed',
  message: `handler error: ${JSON.stringify({ code, message, ...more })}`,
})

/** Where the harness puts a repository: nobody else says it. */
export const folderFor = (url: string) =>
  `/home/ada/code/${url
    .split('/')
    .pop()
    ?.replace(/\.git$/, '')}`

const missing = { code: 'S211', message: 'path not found or not accessible' }

const DEFAULTS: Record<string, (payload: never) => unknown> = {
  'shell::workspace::roots': () => ({ roots: ['/', '/home/ada'] }),
  'shell::workspace::list': ({ path }: { path: string }) => {
    const names = engine.folders[path]
    if (!names) throw missing
    return {
      path,
      entries: names.map((name) => ({
        name,
        path: `${path}/${name}`,
        kind: 'dir',
      })),
    }
  },
  'shell::workspace::validate': ({ path }: { path: string }) => {
    if (!engine.folders[path]) throw missing
    return { path }
  },
  'shell::fs::mkdir': ({ path }: { path: string }) => {
    engine.folders[path] = []
    return { created: true, path }
  },
  'harness::projects::create': (input: {
    name: string
    folders: string[]
  }) => ({
    project: project('prj_new', input.folders[0], { name: input.name }),
    moved: 0,
  }),
  'harness::projects::clone': ({ url }: { url: string }) => ({
    revision: 2,
    project: project('prj_clone', folderFor(url), {
      clone: { id: 'c1', state: 'running', revision: 1 } as never,
    }),
  }),
  'harness::projects::create-new': (input: { name: string }) => ({
    revision: 2,
    project: project('prj_named', '/home/ada/code/notes', {
      name: input.name,
    }),
  }),
}

export const client = {
  browserId: 'test',
  on: () => () => {},
  observe: () => () => {},
  addConnectionStateListener: () => () => {},
  call: async (id: string, payload: Record<string, unknown> = {}) => {
    engine.calls.push([id, payload])
    const answer = engine.answers[id] ?? DEFAULTS[id]
    if (!answer) throw { code: 'function_not_found', message: id }
    return answer(payload as never)
  },
}

export const callsOf = (id: string) =>
  engine.calls.filter(([called]) => called === id).map(([, payload]) => payload)

export function resetEngine(): void {
  engine.calls = []
  engine.answers = {}
  engine.folders = { ...FOLDERS }
}
