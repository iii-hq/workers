import { expect, it } from 'vitest'
import { sharedNames, shortName } from './file-label'

it.each([
  ['src/components/chat/timeline.ts', 'timeline.ts'],
  ['src/components/chat/', 'chat'],
  ['src/chat/index.ts', 'chat/index.ts'],
  ['src/chat/index.test.ts', 'chat/index.test.ts'],
  ['index.ts', 'index.ts'],
  ['/etc/hosts', 'hosts'],
  ['src/a.ts:12-15', 'a.ts:12-15'],
  ['./install.sh', './install.sh'],
  ['/', '/'],
])('calls %s %s', (path, name) => {
  const short = shortName(path)
  expect(short.name).toBe(name)
  expect(short.before + short.name + short.after).toBe(path)
})

it('tells two files of one name apart', () => {
  const shared = sharedNames('moved `old/foo.ts` to `new/foo.ts`, not `b.ts`')
  expect(shortName('old/foo.ts', shared).name).toBe('old/foo.ts')
  expect(shortName('src/b.ts', shared).name).toBe('b.ts')
})

it.each([
  ['#file(src/[one]/widget.ts) #file(src/[two]/widget.ts)', 'widget.ts'],
  ['`my notes/plan.md` and `old notes/plan.md`', 'plan.md'],
  ['#file(old/Dockerfile) #file(new/Dockerfile)', 'Dockerfile'],
  ['#file(ade/chat/) #file(ide/chat/)', 'chat'],
  ['#file( old/a.ts ) #file(new/a.ts)', 'a.ts'],
])('knows a name used twice in %s', (text, name) => {
  expect(sharedNames(text)).toBe(name)
})

it('shows the whole path where the folders are called the same too', () => {
  const shared = sharedNames('`ade/src/a.ts` and `ide/src/a.ts:12`.')
  expect(shortName('ade/src/a.ts', shared).name).toBe('ade/src/a.ts')
  expect(shortName('ide/src/a.ts:12', shared).name).toBe('ide/src/a.ts:12')
})

it('takes a path and its longer form for one file', () => {
  expect(sharedNames('`src/a.ts` is /repo/src/a.ts')).toBe('')
})

it('reads a long line of mentions that never end at once', () => {
  const start = performance.now()
  expect(sharedNames('#file(a/'.repeat(24_000))).toBe('')
  expect(performance.now() - start).toBeLessThan(2000)
})
