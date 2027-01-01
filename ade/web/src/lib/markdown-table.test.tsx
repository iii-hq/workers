import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Markdown } from './markdown'

describe('Markdown tables', () => {
  it('uses the shared responsive table visual in chat content', () => {
    const html = renderToStaticMarkup(
      <Markdown>{`| Field | Type | Notes |
| --- | --- | --- |
| \`name\` | string | Human-readable name. |`}</Markdown>,
    )

    // The shadcn table parts under the console's viewport and frame.
    expect(html).toContain('data-slot="table-container"')
    expect(html).toContain('rounded-lg border border-border')
    expect(html).toContain('data-slot="table-header"')
    expect(html).toContain('data-slot="table-row"')
    expect(html).toContain('data-slot="table-head"')
    expect(html).toContain('data-slot="table-cell"')
    expect(html).not.toContain('uppercase')
    expect(html).not.toContain('font-mono')
    expect(html).toContain('font-code')
  })

  it('lets a wide table scroll instead of clipping its last columns', () => {
    const html = renderToStaticMarkup(
      <Markdown>{`| Function | Description |
| --- | --- |
| shell::exec | Run a command in the foreground and return its full output |`}</Markdown>,
    )

    // The viewport is a keyboard stop, so the overflow scrolls without a mouse.
    expect(html).toMatch(
      /<div [^>]*data-slot="table-container"[^>]*tabindex="0"/,
    )
    // The frame grows with the table, so the viewport has something to scroll.
    expect(html).toMatch(
      /<div [^>]*data-slot="table-frame"[^>]*class="[^"]*\binline-block\b[^"]*\bmin-w-full\b/,
    )
    // Cells wrap their text in a box at most 32ch wide instead of one line.
    expect(html).toMatch(
      /<td [^>]*class="[^"]*\bwhitespace-normal\b[^"]*"[^>]*><span class="[^"]*\bmax-w-\[32ch\][^"]*">Run a command/,
    )
    // Up to the table's end: the button after it is one word.
    expect(html.split('</table>')[0]).not.toContain('whitespace-nowrap')
  })
})
