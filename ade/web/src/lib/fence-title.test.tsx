// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { fenceTitle } from './fence-title'
import { FileNavigationContext } from './file-navigation'
import { Markdown } from './markdown'

it.each([
  ['title="   " app.ts', 'app.ts'],
  ["title=' ' file=src/main.ts", 'src/main.ts'],
  ['title="My file"', 'My file'],
  ['./src/index.ts', './src/index.ts'],
  ['../../package.json', '../../package.json'],
  ['/Users/me/app/package.json {1,3}', '/Users/me/app/package.json'],
  ['src/日本語.ts', 'src/日本語.ts'],
  ['.github/workflows/ci.yml', '.github/workflows/ci.yml'],
  ['app.ts', 'app.ts'],
  ['Dockerfile', 'Dockerfile'],
  ['src/Dockerfile:3', 'src/Dockerfile:3'],
  ['Makefile {2}', 'Makefile'],
  ['src/app', null],
  ['src/app.ts:12-20', 'src/app.ts:12-20'],
  ['app.ts#L3-L9', 'app.ts#L3-L9'],
  ['example.com:8080 src/app.ts:12', 'src/app.ts:12'],
  ['key:12 12:30 127.0.0.1:3000 v1.2:3 {12:20}', null],
  ['https://example.com/file.js:12', null],
  ['v1.2', null],
  ['example.com', null],
  ['... metadata', null],
  ['{1,3} showLineNumbers', null],
  [undefined, null],
])('reads %j as %j', (meta, title) => {
  expect(fenceTitle(meta)).toBe(title)
})

it('reads a very long line in no time', () => {
  const start = performance.now()
  expect(fenceTitle(`${'../'.repeat(20_000)}!`)).toBeNull()
  expect(performance.now() - start).toBeLessThan(500)
})

it('names the file over the code, with its symbol, and opens it', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const open = vi.fn(async () => {})
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const fence = (info: string) => `\`\`\`${info}\nconst a = 1\n\`\`\`\n\n`
  await act(() =>
    root.render(
      <TooltipProvider>
        <FileNavigationContext value={open}>
          <Markdown>
            {fence('ts src/app.ts') +
              fence('ts title="My notes"') +
              fence('ts') +
              fence('ts src/b.ts:12-20')}
          </Markdown>
        </FileNavigationContext>
      </TooltipProvider>,
    ),
  )
  const heads = [...host.querySelectorAll('.chat-code-block__lang')]
  expect(heads.map((head) => head.textContent)).toEqual([
    'src/app.ts',
    'My notes',
    'ts',
    'src/b.ts:12-20',
  ])
  expect(heads[0].querySelector('svg')).not.toBeNull()
  await act(() => heads[0].querySelector('button')?.click())
  expect(open).toHaveBeenCalledWith({ path: 'src/app.ts' }, undefined)
  expect(heads[1].querySelector('button')).toBeNull()
  expect(heads[3].querySelector('svg')).not.toBeNull()
  await act(() => heads[3].querySelector('button')?.click())
  expect(open).toHaveBeenLastCalledWith(
    { path: 'src/b.ts', range: { from: 12, to: 20 } },
    undefined,
  )
  await act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
