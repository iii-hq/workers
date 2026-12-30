import type { ComponentProps, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children, title }: { children?: ReactNode; title?: string }) => (
    <div>
      {title}
      {children}
    </div>
  )
  return new Proxy(
    { uiClasses: new Proxy({}, { get: () => '' }) },
    {
      has: () => true,
      get: (known, name) => (name === 'then' ? undefined : (Reflect.get(known, name) ?? Plain)),
    },
  )
})

const { MemoriesPanel } = await import('../src/page/MemoriesPanel')
const render = (props: Partial<ComponentProps<typeof MemoriesPanel>>) =>
  renderToStaticMarkup(
    <MemoriesPanel
      {...({
        memories: [],
        tags: [],
        tag: null,
        total: 0,
        offset: 0,
        pageSize: 50,
        bank: 'main',
      } as unknown as ComponentProps<typeof MemoriesPanel>)}
      {...props}
    />,
  )

it('shows a tag filter no memory has any more, and the way out of it', () => {
  const html = render({ tag: 'food' })
  expect(html).toContain('mem-ui-tagbtn active')
  expect(html).toContain('#food · 0')
  expect(html).toContain('clear')
  expect(html).toContain('nothing tagged #food')
  expect(html).not.toContain('nothing remembered yet')
})

it('says that a bank is empty only when nothing is filtered', () => {
  const html = render({})
  expect(html).toContain('nothing remembered yet')
  expect(html).not.toContain('mem-ui-tagbtn')
})
