import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Button as ShadcnButton } from '@/components/shadcn/button'
import { Button } from '@/components/ui/Button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'

const SENTENCE = 'Deletes the table and its rows'

describe('risky', () => {
  it('is written on the control that is pressed, once', () => {
    for (const control of [
      <Button key="b" risky={SENTENCE} />,
      <ShadcnButton key="s" risky={SENTENCE} />,
      <IconButton key="i" label="Delete" risky={SENTENCE} />,
      <Pressable key="p" risky={SENTENCE} />,
      <Button key="a" asChild risky={SENTENCE}>
        <a href="/delete">Delete</a>
      </Button>,
    ]) {
      const html = renderToStaticMarkup(control)
      expect(html.split(`data-agent-confirm="${SENTENCE}"`)).toHaveLength(2)
      expect(html).not.toContain('risky')
    }
  })

  it('leaves no trace where it is harmless or not said', () => {
    for (const risky of [false, undefined, ''] as const) {
      const html = renderToStaticMarkup(<Button risky={risky}>Remove</Button>)
      expect(html).not.toMatch(/risky|data-agent-confirm/)
    }
  })
})
