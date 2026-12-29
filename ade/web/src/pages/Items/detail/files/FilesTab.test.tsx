// @vitest-environment jsdom
import { writeDiffPrefs } from '@iii-workers/editor-prefs'
import { QueryClient } from '@tanstack/react-query'
import { act } from 'react'
import { expect, it } from 'vitest'
import type { Talk } from '../../types'
import {
  action,
  answerAt,
  button,
  COMMENT,
  calls,
  commentOn,
  file,
  nearTheEnd,
  part,
  place,
  press,
  REVIEW,
  reload,
  settle,
  show,
  write,
} from './files-tab.fixtures'

it('stops after a part that fails, and goes on when asked to', async () => {
  calls.callWorker
    .mockResolvedValueOnce(part([file('a.ts')], { total: 2, next: 'p2' }))
    .mockRejectedValueOnce(new Error('It broke'))
    .mockResolvedValueOnce(part([file('b.ts')], { total: 2 }))
  await show(answerAt('aaa'))
  expect(place.textContent).toContain('1 of 2 files')
  await act(async () => nearTheEnd())
  await settle()
  expect(place.textContent).toContain('It broke')
  expect(place.querySelector('[data-file="a.ts"]')).not.toBeNull()
  await act(async () => nearTheEnd())
  await settle()
  expect(calls.callWorker).toHaveBeenCalledTimes(2)
  await press('Try again')
  expect(place.querySelector('[data-file="b.ts"]')).not.toBeNull()
  expect(place.textContent).not.toContain('It broke')
})

it('says why there is no code at all', async () => {
  calls.callWorker.mockRejectedValue(new Error('No way to the service'))
  await show(answerAt('aaa'))
  expect(place.textContent).toContain('No way to the service')
  expect(place.textContent).not.toContain('No file has changed')
})

it('folds a ticked file and says when the tick wasn’t kept', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  const box = () => place.querySelector<HTMLElement>('[role=checkbox]')
  await act(async () => box()?.click())
  await settle()
  expect(calls.runAction).toHaveBeenCalledWith(
    expect.objectContaining({ action: 'view_file' }),
    { viewed: true },
  )
  expect(button('Unfold a.ts')).toBeTruthy()
  expect(place.textContent).toContain('1 / 1 viewed')
  calls.runAction.mockRejectedValueOnce(
    Object.assign(new Error('Not yours'), { code: 'forbidden' }),
  )
  await act(async () => box()?.click())
  await settle()
  expect(place.textContent).toContain('Not yours')
  expect(place.textContent).toContain('1 / 1 viewed')
})

it('sends several comments as one review, each with its lines', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Why two?')
  await commentOn('a.ts', 3, 'And three?')
  expect(calls.runAction).not.toHaveBeenCalled()
  await press('Finish review')
  await press('Send 2 comments')
  const on = { path: 'a.ts', head_sha: 'aaa', version: 'v1' }
  expect(calls.runAction.mock.calls).toEqual([
    [
      REVIEW,
      {
        comments: [
          { on: { ...on, new_line: 2 }, body: 'Why two?' },
          { on: { ...on, old_line: 2, new_line: 3 }, body: 'And three?' },
        ],
      },
    ],
  ])
  expect(place.textContent).toContain('The review is sent.')
})

it('sends one after the other where a review takes none, and keeps the rest', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa', [COMMENT]))
  await commentOn('a.ts', 2, 'First')
  await commentOn('a.ts', 3, 'Second')
  calls.runAction
    .mockResolvedValueOnce({})
    .mockRejectedValueOnce(
      Object.assign(new Error('Locked'), { code: 'forbidden' }),
    )
  await press('Finish review')
  await press('Send 2 comments')
  expect(calls.runAction.mock.calls[0][1]).toMatchObject({ text: 'First' })
  expect(place.textContent).toContain('1 comment not sent')
  expect(place.textContent).toContain('Second')
})

it('keeps what was written over a reload and a push, and says so', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Kept')
  await act(async () => calls.comment('a.ts', 3))
  await write('Half a sen')
  expect(place.textContent).not.toContain('earlier commit')

  await reload()
  calls.callWorker.mockResolvedValue(
    part([file('a.ts', { patch: '@@ -1,1 +1,2 @@\n one\n+two' })], {
      head_sha: 'bbb',
    }),
  )
  await show(answerAt('bbb'))
  expect(place.textContent).toContain('Kept')
  expect(place.textContent).toContain('Written on an earlier commit')
  // Its line is gone, so it is written on below the code.
  expect(place.querySelector('textarea')?.value).toBe('Half a sen')
})

it('answers a conversation once, and keeps the text when it fails', async () => {
  const talk: Talk = {
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    body: { markup: 'markdown', value: 'Is this right?' },
    on: { path: 'a.ts', new_line: 2, head_sha: 'aaa' },
    resolved: false,
    can: [action('comment'), action('resolve')],
  }
  calls.callWorker.mockResolvedValue(
    part([file('a.ts')], { threads: [talk], more_threads: 4 }),
  )
  await show(answerAt('aaa'))
  expect(place.querySelector('[data-file="a.ts"]')?.textContent).toContain(
    'Is this right?',
  )
  expect(place.textContent).toContain('4 more conversations')
  calls.runAction.mockRejectedValueOnce(new Error('timed out'))
  await press('Answer')
  await write('It is')
  await press('Answer')
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  expect(place.textContent).toContain('may have been done')
  expect(place.querySelector('textarea')?.value).toBe('It is')
})

it('reads a file that was too big only when asked', async () => {
  calls.callWorker.mockImplementation(async (_worker, _name, { path }) =>
    part([file('big.ts', path ? {} : { patch: null, no_patch: 'too_big' })]),
  )
  await show(answerAt('aaa'))
  expect(place.textContent).toContain('too large to come')
  expect(calls.callWorker).toHaveBeenCalledTimes(1)
  await press('Read it')
  expect(calls.callWorker).toHaveBeenLastCalledWith(
    'made-up',
    'files',
    expect.objectContaining({ path: 'big.ts', head_sha: 'aaa' }),
  )
  expect(place.textContent).not.toContain('too large to come')
})

it('shows one commit alone, without ticks and comments', async () => {
  calls.callWorker.mockImplementation(async (_worker, _name, { commit }) =>
    commit ? part([file('b.ts', { can: null })]) : part([file('a.ts')]),
  )
  const sha = 'c0ffee1'
  const answer = answerAt('aaa')
  await show({
    ...answer,
    talk: [{ id: 'c1', at: '', kind: 'commit', name: 'Lift it', sha }],
  })
  expect(button('Comment on a line')).toBeTruthy()
  await press(/All commits/)
  const choice = [...document.querySelectorAll('[role=menuitemradio]')].find(
    ({ textContent }) => textContent?.includes('Lift it'),
  ) as HTMLElement
  await act(async () => choice.click())
  await settle()
  expect(calls.callWorker).toHaveBeenLastCalledWith(
    'made-up',
    'files',
    expect.objectContaining({ commit: sha, head_sha: 'aaa' }),
  )
  expect(place.querySelector('[data-file="b.ts"]')).not.toBeNull()
  expect(place.querySelector('[role=checkbox]')).toBeNull()
  expect(() => button('Comment on a line')).toThrow()
})

it('reads what is said again after a write, and never the patches', async () => {
  const talk = (resolved: boolean): Talk => ({
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    on: { path: 'a.ts', new_line: 2, head_sha: 'aaa' },
    resolved,
    can: [action('resolve')],
  })
  let resolved = false
  calls.callWorker.mockImplementation(async (_worker, _name, { patches }) =>
    part([file('a.ts', patches ? {} : { patch: null, viewed: resolved })], {
      threads: [talk(resolved)],
      more_threads: resolved ? 2 : 0,
    }),
  )
  await show(answerAt('aaa'))
  expect(calls.callWorker).toHaveBeenCalledTimes(1)
  calls.runAction.mockImplementation(async () => {
    resolved = true
  })
  await press('Resolve')
  expect(calls.callWorker.mock.calls.slice(1)).toEqual([
    ['made-up', 'files', { id: answerAt('aaa').item.id, head_sha: 'aaa' }],
  ])
  // The tick came along, and the patch is still there.
  expect(place.textContent).toContain('1 / 1 viewed')
  expect(place.textContent).toContain('2 more conversations')
  await press('Unfold a.ts')
  expect(button('Open again')).toBeTruthy()
  expect(button('Comment on a line')).toBeTruthy()
})

it('keeps a tick that was made while the conversations are read', async () => {
  const talk: Talk = {
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    can: [action('resolve')],
  }
  let viewed = false
  const waiting: (() => void)[] = []
  calls.callWorker.mockImplementation((_worker, _name, { patches }) => {
    const answer = part([file('a.ts', { viewed })], { threads: [talk] })
    if (patches) return Promise.resolve(answer)
    return new Promise((resolve) => waiting.push(() => resolve(answer)))
  })
  calls.runAction.mockImplementation(async ({ action: name }) => {
    if (name === 'view_file') viewed = true
  })
  await show(answerAt('aaa'))
  await press(/^Conversations not on/)
  await press('Resolve')
  await act(async () =>
    place.querySelector<HTMLElement>('[role=checkbox]')?.click(),
  )
  await settle()
  await act(async () => {
    for (const answer of waiting) answer()
  })
  await settle()
  expect(place.textContent).toContain('1 / 1 viewed')
})

it('reads the patches again when it goes into another branch now', async () => {
  const talk: Talk = {
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    can: [action('resolve')],
  }
  let version = 'v1'
  calls.callWorker.mockImplementation(async () =>
    part([file(`${version}.ts`)], { version, threads: [talk] }),
  )
  await show(answerAt('aaa'))
  version = 'v2'
  await press(/^Conversations not on/)
  await press('Resolve')
  expect(place.querySelector('[data-file="v2.ts"]')).not.toBeNull()
  // The first part, what is said, and the first part again.
  expect(calls.callWorker).toHaveBeenCalledTimes(3)
})

it('starts with every file folded where somebody has set it so', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffFilesCollapsed":true}')
  calls.callWorker.mockResolvedValue(part([file('a.ts'), file('b.ts')]))
  await show(answerAt('aaa'))
  await press('Unfold a.ts')
  expect(button('Fold a.ts')).toBeTruthy()
  expect(button('Unfold b.ts')).toBeTruthy()
  // A tick folds it, and taking it back shows it again.
  const box = () => place.querySelector<HTMLElement>('[role=checkbox]')
  await act(async () => box()?.click())
  await settle()
  expect(button('Unfold a.ts')).toBeTruthy()
  await act(async () => box()?.click())
  await settle()
  expect(button('Fold a.ts')).toBeTruthy()
})

const shown = () =>
  [...place.querySelectorAll('[data-file]')].map((one) =>
    one.getAttribute('data-file'),
  )

it('shows the code before its tests, each part by itself', async () => {
  calls.callWorker
    .mockResolvedValueOnce(
      part([file('pnpm-lock.yaml'), file('a.test.ts'), file('a.ts')], {
        total: 5,
        next: 'p2',
      }),
    )
    .mockResolvedValueOnce(
      part([file('b.test.ts'), file('b.ts')], { total: 5 }),
    )
  await show(answerAt('aaa'))
  const first = ['a.ts', 'a.test.ts', 'pnpm-lock.yaml']
  expect(shown()).toEqual(first)
  await act(async () => nearTheEnd())
  await settle()
  // Nothing moves above somebody who reads the end of the first part.
  expect(shown()).toEqual([...first, 'b.ts', 'b.test.ts'])
})

it('leaves tests out where somebody wants that, but none that is talked about', async () => {
  const talk: Talk = {
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    on: { path: 'said.test.ts', new_line: 2, head_sha: 'aaa' },
  }
  calls.callWorker.mockResolvedValue(
    part(
      [
        file('a.ts', { viewed: true }),
        file('a.test.ts'),
        file('own.test.ts'),
        file('said.test.ts'),
      ],
      { threads: [talk] },
    ),
  )
  await show(answerAt('aaa'))
  await act(async () => calls.comment('own.test.ts', 2))
  await write('Half a sen')
  await act(async () => writeDiffPrefs({ diffHideTestFiles: true }))
  expect(shown()).toEqual(['a.ts', 'own.test.ts', 'said.test.ts'])
  expect(place.textContent).toContain('4 files')
  expect(place.textContent).toContain('1 hidden')
  expect(place.textContent).toContain('1 / 3 viewed')
  // It doesn't go from under somebody's hands either.
  await write('')
  expect(shown()).toContain('own.test.ts')
})

it('leaves out what was viewed, but nothing that is ticked right now', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffHideViewedFiles":true}')
  const talk: Talk = {
    id: 't1',
    at: '2026-12-01T00:00:00Z',
    kind: 'thread',
    on: { path: 'said.ts', new_line: 2, head_sha: 'aaa' },
  }
  calls.callWorker.mockResolvedValue(
    part(
      [
        file('a.ts'),
        file('old.ts', { viewed: true }),
        // Somebody pushed after the tick: it is new again.
        file('again.ts', { viewed: true, changed_since: true }),
        file('said.ts', { viewed: true }),
      ],
      { threads: [talk] },
    ),
  )
  await show(answerAt('aaa'))
  expect(shown().sort()).toEqual(['a.ts', 'again.ts', 'said.ts'])
  expect(place.textContent).toContain('1 hidden')
  // What is hidden was viewed all the same.
  expect(place.textContent).toContain('2 / 4 viewed')
  await act(async () =>
    place
      .querySelector<HTMLElement>('[data-file="a.ts"] [role=checkbox]')
      ?.click(),
  )
  await settle()
  // Folded by its tick, and still there.
  expect(shown()).toContain('a.ts')
  // The next look, and the switch itself, take it out.
  await reload()
  calls.callWorker.mockResolvedValue(part([file('a.ts', { viewed: true })]))
  await show(answerAt('aaa'))
  expect(shown()).toEqual([])
  expect(place.textContent).toContain('Nothing is left to view')
  await press('Show viewed files')
  expect(shown()).toEqual(['a.ts'])
  expect(place.textContent).not.toContain('hidden')
})

it('shows viewed tests again with the switch that hid them', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffHideViewedFiles":true}')
  calls.callWorker.mockResolvedValue(
    part([file('a.test.ts', { viewed: true })]),
  )
  await show(answerAt('aaa'))
  expect(shown()).toEqual([])
  await press('Show viewed files')
  expect(shown()).toEqual(['a.test.ts'])
})

it('says it where only tests have changed, and shows them again', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffHideTestFiles":true}')
  calls.callWorker.mockResolvedValue(part([file('a.test.ts')]))
  await show(answerAt('aaa'))
  expect(shown()).toEqual([])
  await press('Show test files')
  expect(shown()).toEqual(['a.test.ts'])
})

it('doesn’t look empty when only tests have changed', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffHideTestFiles":true}')
  calls.callWorker.mockResolvedValue(part([file('src/a.test.ts')]))
  await show(answerAt('aaa'))
  await press('Show test files')
  expect(place.querySelector('[data-file="src/a.test.ts"]')).not.toBeNull()
})

it('says what it can’t show, and whitespace only where it is that', async () => {
  localStorage.setItem('iii::diff-prefs', '{"diffIgnoreWhitespace":true}')
  const url = 'https://git.example.com/pier/crane/file'
  calls.callWorker.mockResolvedValue(
    part([
      file('space.ts', { patch: '@@ -1 +1 @@\n-one\n+ one' }),
      file('merge.ts', {
        patch: '@@@ -1,1 -1,1 +1,2 @@@\n  one\n++two',
        url,
      }),
      file('broken.ts', { patch: '@@ what @@\n+two' }),
    ]),
  )
  await show(answerAt('aaa'))
  const said = (path: string) =>
    place.querySelector(`[data-file="${path}"]`)?.textContent
  expect(said('space.ts')).toContain('Only whitespace has changed.')
  for (const path of ['merge.ts', 'broken.ts']) {
    expect(said(path)).toContain('This change can’t be shown here.')
    expect(said(path)).not.toContain('whitespace')
  }
  expect(place.querySelector(`a[href="${url}"]`)).not.toBeNull()
})

it('says why a deleted file has no lines', async () => {
  const none = { patch: null, no_patch: 'none' as const }
  calls.callWorker.mockResolvedValue(
    part([
      file('gone.ts', { ...none, status: 'removed', additions: 0 }),
      file('new.ts', { ...none, status: 'added', additions: 0 }),
    ]),
  )
  await show(answerAt('aaa'))
  expect(place.textContent).toContain('A deleted file that was empty')
  expect(place.textContent).toContain('A new file that is empty')
})

it('says no number where the service has not counted every file', async () => {
  calls.callWorker.mockResolvedValue(
    part([
      file('a.ts'),
      file('big.ts', {
        patch: null,
        no_patch: 'none',
        additions: undefined,
        deletions: undefined,
      }),
    ]),
  )
  await show(answerAt('aaa'))
  expect(place.textContent).not.toContain('NaN')
  expect(place.textContent).toContain('2 files')
  // Only the counted file does, in the tree and above its lines: no sum.
  expect(place.querySelectorAll('[aria-label$=" removed"]')).toHaveLength(2)
  expect(place.textContent).toContain('it is too large, or it is not text')
  expect(place.textContent).not.toContain('No line has changed')
})

it('says only once that new commits were pushed', async () => {
  const client = new QueryClient()
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'), client)
  calls.callWorker.mockRejectedValue(
    new Error('invocation_failed: head_moved: #12 has a new commit, bbb.'),
  )
  await act(async () => client.invalidateQueries({ queryKey: ['items'] }))
  await settle()
  expect(place.textContent).toContain('New commits were pushed. Look again')
  expect(place.textContent).not.toContain('bbb')
  // Above the tabs it stands already, with the way to load them.
  await show(answerAt('aaa'), client, 'head')
  expect(place.textContent).not.toContain('Look again')
  expect(place.textContent).not.toContain('Try again')
  expect(place.textContent).toContain('a.ts')
})
