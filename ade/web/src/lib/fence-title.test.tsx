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
              fence('ts')}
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
  ])
  expect(heads[0].querySelector('svg')).not.toBeNull()
  await act(() => heads[0].querySelector('button')?.click())
  expect(open).toHaveBeenCalledWith({ path: 'src/app.ts' }, undefined)
  expect(heads[1].querySelector('button')).toBeNull()
  await act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
