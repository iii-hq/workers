import { afterEach, expect, it, vi } from 'vitest'

const openGeneral = vi.hoisted(() => vi.fn())
vi.mock('@/pages/Configuration/lib/reveal-general-row', () => ({
  openGeneralSettingsRow: openGeneral,
}))

import { onProjectDialogRequest } from '@/components/projects/project-dialog-request'
import { claudeCodePermissions } from '@/lib/chat-permissions'
import { openPermissionNote } from './PermissionNotePill'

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
