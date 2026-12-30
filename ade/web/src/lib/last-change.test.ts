import { expect, it, vi } from 'vitest'
import { lastChangeOf } from './last-change'

const { call } = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('./iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const turn = (turn_id: string, started_at: number, ...paths: string[]) => ({
  turn_id,
  started_at,
  files: paths.map((path) => ({ path })),
})

it('is the newest turn that changed the file, whatever their order', async () => {
  call.mockResolvedValue({
    turns: [
      turn('t2', 20, '/w/a.ts'),
      turn('t3', 30, '/w/b.ts'),
      turn('t1', 10, '/w/a.ts'),
    ],
  })
  expect(await lastChangeOf('/w/a.ts', 's')).toEqual({
    sessionId: 's',
    turnId: 't2',
    path: '/w/a.ts',
  })
  expect(call).toHaveBeenCalledWith('shell::turns::list', { session_id: 's' })
  expect(await lastChangeOf('/w/c.ts', 's')).toBeNull()
})

it('is none when the history can’t be read', async () => {
  call.mockRejectedValue(new Error('away'))
  expect(await lastChangeOf('/w/a.ts', 's')).toBeNull()
})

it('knows a file in the home folder from one of its name elsewhere', async () => {
  const turns = [
    turn('t1', 10, '/home/ada/./.claude/CLAUDE.md'),
    turn('t2', 20, '/repo/.claude/CLAUDE.md'),
  ]
  let home: string | null = '/home/ada'
  call.mockImplementation(async (id: string) =>
    id === 'shell::turns::list' ? { turns } : { home },
  )
  expect(await lastChangeOf('~/.claude/CLAUDE.md', 's')).toMatchObject({
    turnId: 't1',
  })
  home = null
  expect(await lastChangeOf('~/.claude/CLAUDE.md', 's')).toBeNull()
})
