// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { Markdown } from '@/lib/markdown'
import { CodeBlock, shellPromptLines } from './CodeBlock'

function render(source: string, language = '') {
  const container = document.createElement('div')
  container.innerHTML = renderToStaticMarkup(
    <Markdown>{`\`\`\`${language}\n${source}\n\`\`\``}</Markdown>,
  )
  return container
}

describe('CodeBlock', () => {
  it('names the language in the header and offers a copy', () => {
    const container = render('cd expense-tracker\nnpm run dev', 'bash')
    const card = container.querySelector('[data-code-block]')
    expect(card?.getAttribute('data-language')).toBe('bash')
    expect(card?.querySelector('.chat-code-block__lang')?.textContent).toBe(
      'bash',
    )
    expect(card?.querySelector('button[aria-label="Copy code"]')).not.toBeNull()
  })

  it('marks shell command lines for the prompt without touching the text', () => {
    const container = render(
      '# install\ncd expense-tracker\nnpm run dev \\\n  --host\n\necho done',
      'bash',
    )
    const card = container.querySelector('[data-code-block]')
    expect(card?.hasAttribute('data-shell')).toBe(true)
    const lines = [...(card?.querySelectorAll('.token-line') ?? [])]
    expect(lines.map((line) => line.hasAttribute('data-prompt'))).toEqual([
      false,
      true,
      true,
      false,
      false,
      true,
    ])
    expect(card?.querySelector('pre code')?.textContent).toBe(
      '# install\ncd expense-tracker\nnpm run dev \\\n  --host\n\necho done',
    )
  })

  it('leaves non-shell fences without prompts', () => {
    const container = render('const a = 1', 'ts')
    const card = container.querySelector('[data-code-block]')
    expect(card?.hasAttribute('data-shell')).toBe(false)
    expect(card?.querySelector('[data-prompt]')).toBeNull()
    expect(card?.querySelector('.token.keyword')?.textContent).toBe('const')
  })

  it('renders a bare fence as a card with an empty label', () => {
    const container = render('plain text')
    const card = container.querySelector('[data-code-block]')
    expect(card).not.toBeNull()
    expect(card?.getAttribute('data-language')).toBeNull()
    expect(card?.querySelector('.chat-code-block__lang')?.textContent).toBe('')
  })

  it('exposes the prompt rule directly', () => {
    expect(shellPromptLines('ls\n# c\n  cont\n')).toEqual([
      true,
      false,
      false,
      false,
    ])
  })

  it('renders standalone', () => {
    const html = renderToStaticMarkup(<CodeBlock code="ls" language="sh" />)
    expect(html).toContain('data-shell')
    expect(html).toContain('data-prompt')
  })
})

describe('the line wrap', () => {
  it('is on, and a button per block switches it off', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const host = document.body.appendChild(document.createElement('div'))
    const root = createRoot(host)
    await act(() =>
      root.render(
        <TooltipProvider>
          <CodeBlock code={'const a = 1\nconst b = 2'} language="ts" />
        </TooltipProvider>,
      ),
    )
    const pre = () => host.querySelector('pre')
    expect(pre()?.className).toContain('whitespace-pre-wrap')
    // What is selected and copied has the source's lines and no others.
    expect(pre()?.textContent).toBe('const a = 1\nconst b = 2')
    await act(() =>
      host
        .querySelector<HTMLButtonElement>('[aria-label="Wrap lines"]')
        ?.click(),
    )
    expect(
      host
        .querySelector('[aria-label="Wrap lines"]')
        ?.getAttribute('aria-pressed'),
    ).toBe('false')
    expect(pre()?.className).not.toContain('whitespace-pre-wrap')
    await act(() => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
  })
})

describe('Markdown images', () => {
  it('shows a machine path as a file chip, not a broken image', () => {
    const container = document.createElement('div')
    container.innerHTML = renderToStaticMarkup(
      <Markdown>{'![Answer, dark](</Users/me/.context/shot.png>)'}</Markdown>,
    )
    expect(container.querySelector('img')).toBeNull()
    const chip = container.querySelector('[data-image-chip]')
    expect(chip?.textContent).toContain('shot.png')
    expect(chip?.textContent).toContain('Answer, dark')
  })
})

describe('a Markdown block', () => {
  it('is shown as the finished text by the eye', async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const host = document.body.appendChild(document.createElement('div'))
    const root = createRoot(host)
    const show = (text: string, streaming = false) =>
      act(() =>
        root.render(
          <TooltipProvider>
            <Markdown streaming={streaming}>{text}</Markdown>
          </TooltipProvider>,
        ),
      )
    const eyes = () =>
      host.querySelectorAll<HTMLButtonElement>(
        '[aria-label="Show as finished text"]',
      )
    const reply =
      '````md\n---\nname: x\n---\n# Title\n\n```sh\nls\n```\n````\n\n```ts\na\n```'
    // Not while it is being written, and not on other code.
    await show(reply, true)
    expect(eyes()).toHaveLength(0)
    await show(reply)
    expect(eyes()).toHaveLength(1)
    expect(host.querySelector('h1')).toBeNull()
    await act(() => eyes()[0].click())
    expect(eyes()[0].getAttribute('aria-pressed')).toBe('true')
    expect(host.querySelector('h1')?.textContent).toBe('Title')
    expect(host.textContent).not.toContain('name: x')
    await act(() => eyes()[0].click())
    expect(host.querySelector('h1')).toBeNull()
    expect(host.textContent).toContain('name: x')
    // A line at the top and another below aren't values.
    await show('```md\n---\n\nFirst.\n\n---\n\nRest.\n```')
    await act(() => eyes()[0].click())
    expect(host.textContent).toContain('First.')
    await act(() => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
  })
})
