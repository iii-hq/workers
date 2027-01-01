import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { ModeSays } from '@/lib/backend/acp-options'
import {
  PermissionModePicker,
  PermissionModePickerPanel,
} from './PermissionModePicker'

vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))

const GEAR = 'Configure the Auto mode allowlist'

describe('PermissionModePicker', () => {
  it('shows the mode as a capitalised pill', () => {
    const html = renderToStaticMarkup(
      <PermissionModePicker value="manual" onChange={() => {}} />,
    )
    expect(html).toContain('Manual')
    expect(html).not.toContain(GEAR)
  })

  it('carries a gear to the allowlist only in Auto mode', () => {
    const html = renderToStaticMarkup(
      <PermissionModePicker value="auto" onChange={() => {}} />,
    )
    expect(html).toContain('Auto')
    expect(html).toContain(GEAR)
  })

  it('says what the modes mean for the agent', () => {
    const panel = (says?: ModeSays) =>
      renderToStaticMarkup(
        <PermissionModePickerPanel
          value="manual"
          onChange={() => {}}
          onRequestFull={() => {}}
          says={says}
        />,
      )
    expect(panel()).toContain('Asks before each function.')
    const says = 'Codex asks before it changes other files.'
    expect(panel({ manual: says })).toContain(says)
    expect(panel({ manual: says })).not.toContain('Asks before each function.')
    expect(panel({ auto: says })).not.toContain('the rest ask')
  })

  it('names the mode without a choice where this console may not change it', () => {
    const html = renderToStaticMarkup(
      <PermissionModePicker
        value="auto"
        onChange={() => {}}
        lockedReason="Not in the list."
      />,
    )
    expect(html).toContain('aria-label="approval mode: Auto, locked"')
    expect(html).not.toContain('combobox')
    expect(html).not.toContain(GEAR)

    const page = renderToStaticMarkup(
      <PermissionModePickerPanel
        value="auto"
        onChange={() => {}}
        onRequestFull={() => {}}
        lockedReason="Not in the list."
      />,
    )
    expect(page).toContain(
      'This console may not change the permission mode. Not in the list.',
    )
  })
})
