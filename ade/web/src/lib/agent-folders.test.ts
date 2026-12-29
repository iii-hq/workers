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
    [{ command: 'cd /repo && cd ./api/src' }, ['/repo/api/src']],
    [
      { command: 'cd api; git -C /web log', cwd: '/repo' },
      ['/web', '/repo/api'],
    ],
    [{ command: 'if cd /repo; then (A=1 make); fi' }, ['/repo']],
    [{ command: 'cd /my\\ repo # cd /other' }, ['/my repo']],
    [
      { command: 'bash', args: ['-lc', 'cd "/my repo" && ls'], cwd: '/a' },
      ['/a', '/my repo'],
    ],
    // Up from there leads elsewhere when a symlink is on the way.
    [{ command: 'cd ../other', cwd: '/repo/link' }, []],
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
    [{ command: `bash -lc 'printf "hello; cd /other"'`, cwd: '/a' }, ['/a']],
    [{ command: 'echo', args: ['hello; cd /other'], cwd: '/a' }, ['/a']],
    [{ command: 'cat > x <<EOF\ncd /other\nEOF', cwd: '/a' }, ['/a']],
    [{ command: 'echo cd /repo; gcd /repo; grep -C /repo' }, []],
    [undefined, []],
  ])('reads %j', (input, folders) => {
    expect([...new Set(foldersOfCall(input))]).toEqual(folders)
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
    expect(await agentFolders(messages, 'reply', load)).toEqual({
      folders: ['/a', '/b'],
      complete: true,
    })
    expect(load).not.toHaveBeenCalled()
    expect(await agentFolders(messages, 'gone', load)).toEqual({
      folders: [],
      complete: true,
    })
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
    expect(await agentFolders(messages, 'reply', load)).toEqual({
      folders: ['/new', '/old'],
      complete: true,
    })
    expect(load).toHaveBeenCalledWith(['1'])
  })

  it('says when it could not ask for the others', async () => {
    const load = vi.fn().mockRejectedValue(new Error('timeout'))
    const messages = [
      call('1', undefined, { unloaded: true }),
      call('2', { cwd: '/new' }),
      reply,
    ]
    expect(await agentFolders(messages, 'reply', load)).toEqual({
      folders: ['/new'],
      complete: false,
    })
  })
})
