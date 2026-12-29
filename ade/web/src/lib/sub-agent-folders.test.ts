import { describe, expect, it, vi } from 'vitest'
import { subAgentFolders } from './sub-agent-folders'

const child = (created_at: number, root: unknown, parent = 'chat') => ({
  session_id: `s-${created_at}`,
  created_at,
  metadata: { parent_session_id: parent, fs_scope: { root } },
})
const list = (sessions: unknown[], next_cursor?: string) =>
  vi.fn(async () => ({ sessions, next_cursor }))

describe('subAgentFolders', () => {
  it('names those started by then, the latest first, each once', async () => {
    const call = list([
      child(1, '/wt/a'),
      child(3, '/wt/b'),
      child(2, '/wt/a'),
      child(9, '/wt/later'),
      child(2, '/wt/other', 'another chat'),
      child(2, undefined),
      { session_id: 'bare', created_at: 1 },
    ])
    expect(await subAgentFolders('chat', 5, call)).toEqual({
      folders: ['/wt/b', '/wt/a'],
      complete: true,
    })
    expect(call).toHaveBeenCalledExactlyOnceWith('session::list', {
      metadata: { parent_session_id: 'chat' },
      limit: 200,
    })
  })

  it('says when there are more', async () => {
    const many = Array.from({ length: 9 }, (_, i) => child(i, `/wt/${i}`))
    const { folders, complete } = await subAgentFolders('chat', 99, list(many))
    expect([folders[0], folders.length, complete]).toEqual(['/wt/8', 8, false])
    const page = list([child(1, '/wt/a')], 'next')
    expect((await subAgentFolders('chat', 99, page)).complete).toBe(false)
  })
})
