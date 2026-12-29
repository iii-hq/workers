import { describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { agentFolders, foldersOfCall } from './agent-folders'

describe('foldersOfCall', () => {
  it.each<[unknown, string[]]>([
    [{ command: 'cd /repo && ls' }, ['/repo']],
    [{ command: 'cd "/my repo"' }, ['/my repo']],
    [{ command: ['bash', '-lc', 'cd /repo\nmake'] }, ['/repo']],
    [{ command: 'sh -c "cd /repo && ls"' }, ['/repo']],
    [{ command: 'git -c a=b -C /repo status' }, ['/repo']],
    [{ command: 'git', args: ['-C', '/repo', 'log'] }, ['/repo']],
    [{ function: 'shell::exec', payload: { cwd: '/repo/' } }, ['/repo']],
    // Where it ends up counts, not what it came through.
    [{ command: 'cd /b; make', cwd: '/a' }, ['/b']],
    [{ command: 'cd /repo && cd api/src/..' }, ['/repo/api']],
    [
      { command: 'cd api; git -C ../web log', cwd: '/repo' },
      ['/repo/web', '/repo/api'],
    ],
    // Only the shell knows what these stand for, or where they start.
    [{ command: 'cd /repo && cd $X' }, []],
    [{ command: 'cd /a/*; cd src' }, []],
    [{ command: 'cd -' }, []],
    [{ command: 'cd ~/repo' }, []],
    // No change of folder on this machine.
    [{ command: 'ssh host "cd /srv && ls"' }, []],
    [{ command: 'cd /b && docker run x sh -c "cd /srv"', cwd: '/a' }, ['/b']],
    [{ command: 'cd /srv/docker/app && make', cwd: '/a' }, ['/srv/docker/app']],
    [{ command: 'git commit -m "x; cd /y"', cwd: '/a' }, ['/a']],
    [{ sandbox_id: 's', cmd: 'bash', args: ['-lc', 'cd /tmp'] }, []],
    [{ command: 'ls', cwd: '/x', target: { sandbox_id: 's' } }, []],
    [{ command: 'ls', cwd: '/x', target: { kind: 'host' } }, ['/x']],
    [{ command: 'echo cd /repo; gcd /repo; grep -C /repo' }, []],
    [undefined, []],
  ])('reads %j', (input, folders) => {
    expect(foldersOfCall(input)).toEqual(folders)
  })
})

describe('agentFolders', () => {
  const call = (
    id: string,
    input?: unknown,
    over: Partial<FunctionCallMessage> = {},
  ): Message => ({
    id: `${id}:0`,
    role: 'function-call',
    functionId: 'shell::exec',
    functionCallId: `call-${id}`,
    createdAt: 0,
    input,
    ...over,
  })
  const reply: Message = {
    id: 'reply',
    role: 'assistant',
    content: 'See `a.ts`',
    createdAt: 0,
  }

  it('names the latest first, each once, and nothing after the reply', async () => {
    const load = vi.fn()
    const messages = [
      call('1', { cwd: '/a/' }),
      call('2', { cwd: '/b' }),
      call('3', { cwd: '/a' }),
      reply,
      call('4', { cwd: '/later' }),
    ]
    expect(await agentFolders(messages, 'reply', load)).toEqual(['/a', '/b'])
    expect(load).not.toHaveBeenCalled()
    expect(await agentFolders(messages, 'gone', load)).toEqual([])
  })

  it('asks for what the page left out', async () => {
    const load = vi.fn(
      async () => new Map([['call-1', { command: 'cd /old && ls' }]]),
    )
    const messages = [
      call('1', undefined, { unloaded: true }),
      call('2', { cwd: '/new' }),
      reply,
    ]
    expect(await agentFolders(messages, 'reply', load)).toEqual([
      '/new',
      '/old',
    ])
    expect(load).toHaveBeenCalledWith(['1'])
  })

  it('keeps the folders it has when the others cannot be asked for', async () => {
    const load = vi.fn().mockRejectedValue(new Error('timeout'))
    const messages = [
      call('1', undefined, { unloaded: true }),
      call('2', { cwd: '/new' }),
      reply,
    ]
    expect(await agentFolders(messages, 'reply', load)).toEqual(['/new'])
  })
})
