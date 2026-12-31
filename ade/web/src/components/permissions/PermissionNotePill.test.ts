import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, expect, it, vi } from 'vitest'

const openGeneral = vi.hoisted(() => vi.fn())
vi.mock('@/pages/Configuration/lib/reveal-general-row', () => ({
  openGeneralSettingsRow: openGeneral,
}))

import { onProjectDialogRequest } from '@/components/projects/project-dialog-request'
import { claudeCodePermissions } from '@/lib/chat-permissions'
import { openPermissionNote, PermissionNoteIcon } from './PermissionNotePill'

afterEach(() => openGeneral.mockClear())

// Prevents: a click that does nothing where no page shows the dialog.
it("opens the project's dialog, or the general setting where nobody shows it", () => {
  const note = claudeCodePermissions(null, true, 'p_1')
  const show = vi.fn()
  const off = onProjectDialogRequest(show)
  openPermissionNote(note)
  expect(show).toHaveBeenCalledWith({ mode: 'edit', projectId: 'p_1' })
  expect(openGeneral).not.toHaveBeenCalled()
  off()
  openPermissionNote(note)
  expect(openGeneral).toHaveBeenCalledOnce()
})

// Prevents: a phone, with room for the icon only, that shows iii's Manual where
// Claude Code changes files without asking.
it.each([
  ['default', 'shield'],
  ['plan', 'shield'],
  ['acceptEdits', 'shield-check'],
  ['auto', 'shield-check'],
  ['dontAsk', 'shield-check'],
  [null, 'shield-check'],
  ['bypassPermissions', 'shield-off'],
])('Claude Code in %s has the icon %s', (mode, icon) => {
  const note = claudeCodePermissions(mode, false)
  expect(
    renderToStaticMarkup(createElement(PermissionNoteIcon, { note })),
  ).toContain(`data-iii-icon="${icon}"`)
})
