import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { PermissionModeNotice } from './PermissionModeNotice'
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

  it('names no mode while it is not known', () => {
    const html = renderToStaticMarkup(
      <PermissionModePicker value="auto" onChange={() => {}} loading />,
    )
    expect(html).toContain('Loading')
    expect(html).not.toMatch(/>(Manual|Auto|Full)</)
    expect(html).not.toContain(GEAR)
    const page = renderToStaticMarkup(
      <PermissionModePickerPanel
        value={null}
        onChange={() => {}}
        onRequestFull={() => {}}
        disabled
      />,
    )
    expect(page).toContain('Manual')
    expect(page).not.toMatch(/checked(=|>)/)
  })

  it('says what became of a pick that did not take effect', () => {
    const say = (
      notice: Parameters<typeof PermissionModeNotice>[0]['notice'],
    ) =>
      renderToStaticMarkup(
        <PermissionModeNotice notice={notice} onDismiss={() => {}} />,
      )
    const refused = say({ kind: 'refused', reason: 'state is unavailable' })
    expect(refused).toContain('Permission mode not changed')
    expect(refused).toContain('state is unavailable')
    const lost = say({ kind: 'unanswered', asked: 'full' })
    expect(lost).toContain('not confirmed')
    expect(lost).toContain('Full may still take effect')
    expect(say({ kind: 'late', mode: 'full' })).toContain('is now Full')
  })
})
