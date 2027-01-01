import { describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage, Message } from '@/types/chat'
import { agentFolders, foldersOfCall } from './agent-folders'

describe('foldersOfCall', () => {
  it.each<[unknown, string[]]>([
    [{ command: 'cd /repo && ls' }, ['/repo']],
    [{ command: 'cd "/my repo"' }, ['/my repo']],
    [{ command: 'cd /my\\ repo # cd /other' }, ['/my repo']],
    [{ command: ['bash', '-lc', 'cd /repo\nmake'] }, ['/repo']],
    [{ command: 'bash', args: ['-lc', 'cd "/my repo" && ls'] }, ['/my repo']],
    [{ command: 'sh -c "cd /repo && ls"' }, ['/repo']],
    [{ command: 'git -c a=b -C /repo status' }, ['/repo']],
    [{ command: 'git', args: ['-C', '/repo', 'log'] }, ['/repo']],
    [{ command: 'if cd /repo; then (A=1 make); fi' }, ['/repo']],
    [
      { command: 'cd /repo>/dev/null 2>&1; cd 2>/dev/null /b' },
      ['/repo', '/b'],
    ],
    [{ function: 'shell::exec', payload: { cwd: '/repo/' } }, ['/repo']],
    // Whatever it goes through counts.
    [{ command: 'cd /b; make', cwd: '/a' }, ['/a', '/b']],
    [{ command: 'cd /b || cd /c' }, ['/b', '/c']],
    [{ command: 'cd /repo && cd ./api && ls' }, ['/repo', '/repo/api']],
    [
      { command: 'H=$(cd /b && pwd); cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [{ command: '(cd /b) && cd src', cwd: '/a' }, ['/a', '/b', '/a/src']],
    // A pipe or a `&` has a shell of its own.
    [{ command: 'cd /b | cat; cd src', cwd: '/a' }, ['/a', '/b', '/a/src']],
    [
      { command: 'cd /b && make & wait; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [{ command: 'cd /b && ls | cat; cd src' }, ['/b', '/b/src']],
    [
      { command: 'cd /b &&\ncd src |\ncat\ncd lib' },
      ['/b', '/b/src', '/b/lib'],
    ],
    [{ command: 'cd /b || (cd /c; ls) | cat; cd src' }, ['/b', '/c', '/b/src']],
    [
      { command: 'make &> /tmp/log; cd /b |& cat; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: '{ cd /b; ls; } | cat; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: '{ cd /b; ls; } && make & wait; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'cd /b && { ls; } & cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'for f in *; do echo $f; done | sort; cd /b', cwd: '/a' },
      ['/a', '/b'],
    ],
    [{ command: 'if cd /b; then make; fi; cd src' }, ['/b', '/b/src']],
    [{ command: 'true && \\\ncd /b &&\\\n cd src' }, ['/b', '/b/src']],
    [
      { command: 'time -p { cd /b; ls; } | cat; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [{ command: 'cd /b && { (make) & cd src; }' }, ['/b', '/b/src']],
    [
      {
        command: 'while read x; do cd /b; done < <(ls) | cat; cd src',
        cwd: '/a',
      },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'case x in x) ls;; esac; cd src', cwd: '/a' },
      ['/a', '/a/src'],
    ],
    [{ command: 'cd /b # so \\\ncd src' }, ['/b', '/b/src']],
    [
      { command: 'git commit -m "fix #12" && \\\n cd /b && cd src' },
      ['/b', '/b/src'],
    ],
    [
      { command: 'case $x in a) cd /b;; b) cd src;; esac', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [{ command: 'files=(); cd /b && cd src' }, ['/b', '/b/src']],
    // What may not run, and nothing after it that depends on it.
    [{ command: 'false && cd /b; ls', cwd: '/a' }, ['/a', '/b']],
    [
      { command: 'x && cd /b; cd /c && cd src', cwd: '/a' },
      ['/a', '/b', '/c', '/c/src'],
    ],
    [
      { command: 'if x; then cd /b && cd src; fi', cwd: '/a' },
      ['/a', '/b', '/b/src'],
    ],
    // A `cd` is taken to work, and what stands behind an `||` not to run.
    [{ command: 'cd /b || exit 1; cd src' }, ['/b', '/b/src']],
    [
      { command: 'cd /b || { echo no; exit 1; }\ncd src' },
      ['/b', '/b/src'],
    ],
    [{ command: 'cd /a && cd /b; cd src', cwd: '/a' }, ['/a', '/b', '/b/src']],
    [
      { command: 'if x; then :; elif cd /b; then cd src; fi', cwd: '/a' },
      ['/a', '/b', '/b/src'],
    ],
    [
      { command: '(case x in x) cd /b;; esac); cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'case $x in (a|c) (cd /b);; (b) cd src;; esac', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'for x in 1 2; do cd /b && cd src; done', cwd: '/a' },
      ['/a', '/b', '/b/src'],
    ],
    [{ command: 'echo case in x; (cd /b)', cwd: '/a' }, ['/a', '/b']],
    [
      { command: 'case $(uname) in L) cd /b;; *) cd src;; esac', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    // Below the chat's own folder, or one that counts already.
    [{ command: 'cd api && ls; cd -' }, []],
    [
      { command: 'timeout 60 git -C /repo diff; sudo -u me sh -c "cd /b"' },
      ['/repo', '/b'],
    ],
    [{ command: "env -i A=1 bash -c 'cd /repo'" }, ['/repo']],
    [{ command: 'time cd /repo && make' }, ['/repo']],
    [
      { command: 'env', args: ['-C', '/tmp/a', 'bash', '-lc', 'pwd'] },
      ['/tmp/a'],
    ],
    [
      { command: 'env --chdir=/a sh -c "cd b"; sudo -D /c make; cd src' },
      ['/a', '/a/b', '/c'],
    ],
    [{ command: 'env -iC/a make; sudo -n -u me -D /b make' }, ['/a', '/b']],
    [{ command: 'timeout -k 5 60 env -u X -C /a make' }, ['/a']],
    [
      { command: 'sudo -iu bob -D /c make; sudo --chroot /x -D /d ls' },
      ['/c', '/d'],
    ],
    [{ command: 'timeout $T env -C /a make' }, ['/a']],
    [{ command: 'sudo -u git git -C /repo pull' }, ['/repo']],
    [
      { command: 'env -C /git bash -c "cd b"; time { cd /c; }' },
      ['/git', '/git/b', '/c'],
    ],
    [
      { command: 'nohup setsid sh -c "cd /a"; sudo ionice -c 3 git -C /b gc' },
      ['/a', '/b'],
    ],
    // Through a program that isn't known, but not onto another disk.
    [{ command: 'timeout 600 slot bash -c "cd /a && make"' }, ['/a']],
    [
      { command: 'ls | sudo xargs git -C /a add; sudo flock /l git -C /b gc' },
      ['/a', '/b'],
    ],
    [{ command: 'time { timeout 5 git -C /a pull; }' }, ['/a']],
    [
      {
        command:
          'timeout 600 slot env -C /a git status; time { sudo -D /b make; }',
      },
      ['/a', '/b'],
    ],
    [{ command: 'sudo ionice --class idle git -C /a gc' }, ['/a']],
    [{ command: 'timeout 9 docker run x sh -c "cd /srv"', cwd: '/a' }, ['/a']],
    [{ command: 'env; timeout; sudo -u; nice -n 5' }, []],
    // Options of the program that they run.
    [{ command: 'timeout 60 curl -D - http://x', cwd: '/a' }, ['/a']],
    [{ command: 'sudo install -D -m 644 a b', cwd: '/a' }, ['/a']],
    [{ command: 'timeout 60 rg -C 3 foo', cwd: '/a' }, ['/a']],
    [{ command: 'env A=1 make -C /b', cwd: '/a' }, ['/a']],
    // Words that are only words.
    [{ command: 'ssh host "cd /srv && ls"' }, []],
    [{ command: 'cd /b && docker run x sh -c "cd /srv"' }, ['/b']],
    [{ command: 'git commit -m "x; cd /y"', cwd: '/a' }, ['/a']],
    [{ command: `bash -lc 'printf "x; cd /y"'`, cwd: '/a' }, ['/a']],
    [{ command: 'echo', args: ['x; cd /y'], cwd: '/a' }, ['/a']],
    [{ command: 'echo cd /y; gcd /y; grep -C /y' }, []],
    // Another disk.
    [{ sandbox_id: 's', cmd: 'bash', args: ['-lc', 'cd /tmp'] }, []],
    [{ command: 'ls', cwd: '/x', target: { sandbox_id: 's' } }, []],
    [{ command: 'ls', cwd: '/x', target: { kind: 'host' } }, ['/x']],
    [undefined, []],
  ])('reads %j', (input, folders) => {
    expect(foldersOfCall(input)).toEqual({ folders, complete: true })
  })

  it.each<[unknown, string[]]>([
    [{ command: 'cd /repo && cd $X && ls' }, ['/repo']],
    [{ command: 'cd /a/*' }, []],
    [{ command: 'cd ~/repo' }, []],
    [{ command: 'cd' }, []],
    [{ command: 'git -C "$WT" log', cwd: '/a' }, ['/a']],
    [{ command: 'echo "at $(git -C /b show HEAD)"', cwd: '/a' }, ['/a']],
    [{ command: 'D="$(cd /b && pwd)"' }, []],
    [{ command: 'D=`cd /b && pwd`; ls' }, []],
    // A symlink on the way leads up to somewhere else.
    [{ command: 'cd ../other', cwd: '/repo/link' }, ['/repo/link']],
    [{ command: 'ls', cwd: '/repo/link/../other' }, []],
    [{ command: 'f() { cd /b; }; cd src', cwd: '/a' }, ['/a', '/b', '/b/src']],
    // Back at one of the places before.
    [{ command: 'cd /b; cd -; cd src', cwd: '/a' }, ['/a', '/b']],
    [{ command: 'pushd /b; popd; git -C src log' }, ['/b']],
    // After what may not have run.
    [{ command: 'false && cd /b; cd src; pwd', cwd: '/a' }, ['/a', '/b']],
    [{ command: 'false && cd /b || cd src', cwd: '/a' }, ['/a', '/b']],
    [{ command: 'cd /b || cd /c && cd src' }, ['/b', '/c']],
    [{ command: 'if x; then cd /b; fi; cd src', cwd: '/a' }, ['/a', '/b']],
    [
      { command: 'if x; then cd /b; else cd src; fi; cd lib', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'case $x in a) cd /b;; b) ls;; esac; cd src', cwd: '/a' },
      ['/a', '/b'],
    ],
    [{ command: 'for x in 1; do cd /b; done; cd src' }, ['/b']],
    [
      { command: 'false && cd /b || true && cd src', cwd: '/a' },
      ['/a', '/b'],
    ],
    [{ command: 'function f { cd /b; }; f; cd src', cwd: '/a' }, ['/a', '/b', '/b/src']],
    [{ command: 'cat <<E\ntext\nE\nenv -C /b pwd', cwd: '/a' }, ['/a']],
    // The second round begins in `src`.
    [
      { command: 'while cd src; do [ -e x ] && break; done', cwd: '/a' },
      ['/a', '/a/src'],
    ],
    [{ command: 'for x in 1 2; do cd src; done', cwd: '/a' }, ['/a', '/a/src']],
    // Where a shell is after these, not every shell agrees on.
    [{ command: 'ls | cd /b; cd src', cwd: '/a' }, ['/a', '/b', '/a/src']],
    [
      {
        command: 'ls | while read f; do cd /b; done; cd src',
        cwd: '/a',
      },
      ['/a', '/b', '/a/src'],
    ],
    [
      { command: 'ls | { read x; cd /b; }; cd src', cwd: '/a' },
      ['/a', '/b', '/a/src'],
    ],
    [{ command: 'cat > "$F"<<\'EOF\'\ncd /y\nEOF\ncd /b', cwd: '/a' }, ['/a']],
  ])('says that it cannot read all of %j', (input, folders) => {
    expect(foldersOfCall(input)).toEqual({ folders, complete: false })
  })

  it('takes no time over a long or broken script', () => {
    const start = performance.now()
    for (const piece of ['"', "'", '\\', '#', '(', '<', 'cd /a;', 'a"b'])
      foldersOfCall({ command: piece.repeat(20_000) })
    expect(performance.now() - start).toBeLessThan(2_000)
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
      former: [],
      complete: true,
    })
    expect(load).not.toHaveBeenCalled()
    expect(await agentFolders(messages, 'gone', load)).toEqual({
      folders: [],
      former: [],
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
      former: [],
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
      former: [],
      complete: false,
    })
  })

  it('names the folders the chat had, apart from where commands went', async () => {
    const messages = [
      call('1', { command: 'ls' }, { root: '/other' }),
      call('2', { cwd: '/repo/z' }, { root: '/repo' }),
      call('3', { path: 'a.ts' }, { root: '/repo' }),
      reply,
    ]
    expect(await agentFolders(messages, 'reply', vi.fn())).toEqual({
      folders: ['/repo/z'],
      former: ['/repo', '/other'],
      complete: true,
    })
  })

  it('says when there were more folders or calls than it takes', async () => {
    const went = Array.from({ length: 9 }, (_, i) =>
      call(`${i}`, { cwd: `/w${i}` }),
    )
    const found = await agentFolders([...went, reply], 'reply', vi.fn())
    expect(found.folders).toHaveLength(8)
    expect(found.complete).toBe(false)
    const many = Array.from({ length: 201 }, (_, i) =>
      call(`${i}`, undefined, { unloaded: true }),
    )
    const load = vi.fn(
      async (ids: string[]) => new Map(ids.map((id) => [`call-${id}`, {}])),
    )
    expect((await agentFolders([...many, reply], 'reply', load)).complete).toBe(
      false,
    )
    expect(load.mock.calls[0][0]).toHaveLength(200)
  })
})
