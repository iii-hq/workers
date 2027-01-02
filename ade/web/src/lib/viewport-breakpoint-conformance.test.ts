import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

/**
 * Panel layouts respond to the pane, not the viewport (ade/skills/design-system.md,
 * "Numbers" and "Do / Don't"):
 * `@container` on the region and `@2xl:` / `@3xl:` / `@5xl:` inside. The
 * one legitimate viewport-wide switch is the console chrome's phone-vs-
 * desktop presentation at 640px: bottom sheet vs popover, the phone menu,
 * 16px inputs and 48px touch targets on phones, safe-area padding.
 *
 * This is a ratchet. A file may keep viewport utilities only while it is
 * listed here with a reason, and never more of them than it has today.
 */
const srcRoot = fileURLToPath(new URL('../', import.meta.url))

const TOUCH = 'phone chrome: 48px touch targets and 16px text below 640px'
const SHEET =
  'phone chrome: bottom sheet rows at 56px/16px vs desktop popover rows'

const viewportAllowlist: Record<string, { max: number; reason: string }> = {
  'App.tsx': {
    max: 14,
    reason:
      'phone chrome: the workspace strip snaps one panel at a time on phones, dialog sized against the viewport',
  },
  'components/CommandPalette.tsx': {
    max: 15,
    reason:
      'phone chrome: full-screen on phones vs a centred dialog, keyboard hints only where a keyboard is',
  },
  'components/chat/ActiveSubagentChips.tsx': { max: 1, reason: TOUCH },
  'components/chat/AddProviderPanel.tsx': { max: 8, reason: SHEET },
  'components/chat/AttachmentButton.tsx': { max: 1, reason: TOUCH },
  'components/chat/ChatView.tsx': {
    max: 4,
    reason: 'phone chrome: phone header hides the status dot; touch sizes',
  },
  'components/chat/checklist/ChecklistDock.tsx': { max: 1, reason: TOUCH },
  'components/chat/Composer.tsx': {
    max: 4,
    reason: 'phone chrome: the toolbar folds into the one-line phone composer',
  },
  'components/chat/CopyMessageButton.tsx': { max: 1, reason: TOUCH },
  'components/chat/QueuedStrip.tsx': {
    max: 2,
    reason:
      'phone chrome: 16px rows on phones, the keyboard hint only where a keyboard is',
  },
  'components/chat/DirectoryPicker.tsx': {
    max: 94,
    reason: `${SHEET} (the sheet switches at 768px, see mobileSheet)`,
  },
  'components/chat/EmptyState.tsx': { max: 11, reason: TOUCH },
  'components/chat/Message.tsx': {
    max: 27,
    reason: 'phone chrome: hover-revealed actions need a pointer; 16px copy',
  },
  'components/chat/ModelPicker.tsx': { max: 1, reason: TOUCH },
  'components/chat/model-picker/ComposerControl.tsx': { max: 5, reason: TOUCH },
  'components/chat/model-picker/ComposerEffortColumn.tsx': {
    max: 1,
    reason: 'phone chrome: a swipe goes on to the page around it',
  },
  'components/chat/model-picker/DockedModelPicker.tsx': {
    max: 9,
    reason: 'phone chrome: the effort goes under the models on a phone',
  },
  'components/chat/model-picker/ModelPickerList.tsx': {
    max: 1,
    reason: 'phone chrome: a swipe goes on to the page around it',
  },
  'components/chat/model-picker/ProviderModelPicker.tsx': {
    max: 1,
    reason: 'phone chrome: the popup takes the width of the phone',
  },
  'components/chat/ReasoningEffortSlider.tsx': { max: 2, reason: TOUCH },
  'components/chat/model-picker/looks/classic/Columns.tsx': {
    max: 1,
    reason: TOUCH,
  },
  'components/chat/model-picker/looks/classic/LastLine.tsx': {
    max: 1,
    reason: 'phone chrome: what a narrow line leaves out',
  },
  'components/chat/model-picker/looks/classic/Rows.tsx': {
    max: 2,
    reason: 'phone chrome: what a narrow row leaves out',
  },
  'components/chat/model-picker/looks/classic/index.tsx': {
    max: 6,
    reason: 'phone chrome: the popup takes the width of the phone',
  },
  'components/chat/model-picker/looks/iii/Columns.tsx': {
    max: 2,
    reason: 'phone chrome: the list takes the width of the phone',
  },
  'components/chat/model-picker/looks/iii/EffortHeading.tsx': {
    max: 1,
    reason: 'phone chrome: the levels start under the models',
  },
  'components/chat/model-picker/looks/iii/ModelListRow.tsx': {
    max: 1,
    reason: TOUCH,
  },
  'components/chat/model-picker/looks/iii/ModelPickerSidebar.tsx': {
    max: 2,
    reason:
      'phone chrome: as wide as the levels under it are moved in, a swipe goes on to the page around it',
  },
  'components/chat/model-picker/looks/iii/SearchInput.tsx': {
    max: 1,
    reason: TOUCH,
  },
  'components/chat/model-picker/looks/iii/index.tsx': {
    max: 12,
    reason: 'phone chrome: the levels go under the models on a phone',
  },
  'components/chat/model-picker/looks/t3/ModelListRow.tsx': {
    max: 1,
    reason: TOUCH,
  },
  'components/chat/model-picker/looks/t3/ModelPickerSidebar.tsx': {
    max: 1,
    reason: 'phone chrome: a swipe goes on to the page around it',
  },
  'components/chat/model-picker/looks/t3/SearchInput.tsx': {
    max: 1,
    reason: TOUCH,
  },
  'components/chat/model-picker/looks/t3/index.tsx': {
    max: 11,
    reason: 'phone chrome: the effort goes under the models on a phone',
  },
  'components/chat/ModelWaitingIndicator.tsx': { max: 2, reason: TOUCH },
  'components/chat/ProviderSettingsForm.tsx': { max: 15, reason: TOUCH },
  'components/chat/SessionAddonsPicker.tsx': { max: 1, reason: TOUCH },
  'components/chat/SystemNotice.tsx': { max: 29, reason: TOUCH },
  'components/chat/SystemPromptPicker.tsx': { max: 3, reason: TOUCH },
  'components/chat/engine/ObserveView.tsx': { max: 10, reason: TOUCH },
  'components/chat/harness/SpawnView.tsx': { max: 7, reason: TOUCH },
  'components/chat/sandbox/ErrorCard.tsx': { max: 18, reason: TOUCH },
  'components/permissions/FullModeConfirmDialog.tsx': {
    max: 8,
    reason: 'phone chrome: stacked 48px buttons in the phone dialog',
  },
  'components/sidebar/ConversationSidebar.tsx': { max: 4, reason: TOUCH },
  'components/observer-activity/ObserverActivityCard.tsx': {
    max: 18,
    reason: TOUCH,
  },
  'components/observer-activity/ObserverDetails.tsx': { max: 7, reason: TOUCH },
  'components/ui/ActivityMetadata.tsx': { max: 2, reason: TOUCH },
  'components/ui/ComposerPill.tsx': {
    max: 2,
    reason:
      'phone chrome: the pill is 40px/16px on touch, 32px/14px on desktop',
  },
  'components/ui/ActivityStatus.tsx': { max: 2, reason: TOUCH },
  'components/ui/Badge.tsx': { max: 1, reason: TOUCH },
  'components/ui/BottomSheet.tsx': {
    max: 2,
    reason: 'phone chrome: the phone bottom sheet itself',
  },
  'components/ui/ConfirmDialog.tsx': {
    max: 4,
    reason:
      'phone chrome: stacked confirmation actions with 48px touch targets',
  },
  'components/ui/Dialog.tsx': { max: 3, reason: TOUCH },
  'components/ui/ImageViewer.tsx': { max: 5, reason: TOUCH },
  'components/ui/Input.tsx': { max: 2, reason: TOUCH },
  'components/ui/JumpPill.tsx': { max: 2, reason: TOUCH },
  'components/ui/SearchField.tsx': { max: 3, reason: TOUCH },
  'components/ui/OpenDetailsAffordance.tsx': { max: 5, reason: TOUCH },
  'components/ui/PageChrome.tsx': { max: 3, reason: TOUCH },
  'components/ui/RawValueInput.tsx': {
    max: 2,
    reason: 'phone chrome: the input and its button stack as 44px rows',
  },
  'components/ui/Select.tsx': {
    max: 8,
    reason:
      'phone chrome: touch sizes and 16px text; the toolbar pill is 40px on touch, 32px on desktop like the model pill',
  },
  'components/ui/Selector.tsx': { max: 2, reason: TOUCH },
  'components/ui/SettingsDeck.tsx': { max: 4, reason: TOUCH },
  'components/workspace/TabStrip.tsx': { max: 7, reason: TOUCH },
  'components/workspace/WorkspaceHeader.tsx': {
    max: 2,
    reason: 'phone chrome: phone header vs desktop menu bar',
  },
  'components/workspace/pane-controls.tsx': {
    max: 5,
    reason: 'phone chrome: split handles and pane rails need a pointer',
  },
}

/** CSS files that may keep width media queries, with today's count. */
const cssMediaAllowlist: Record<string, { max: number; reason: string }> = {
  'components/chat/ReasoningEffortSlider.css': {
    max: 1,
    reason: 'phone chrome: a wide settings page has it on one row',
  },
  'index.css': {
    max: 4,
    reason:
      'phone chrome: the one-line phone composer, 16px editor text, side-by-side panel motion, where the shell chrome ends for overlays',
  },
  'styles/ui-recipes.css': {
    max: 4,
    reason:
      'phone chrome: touch heights, 48px switch hit area and 16px settings text',
  },
  'pages/Workers/workers.css': {
    max: 1,
    reason:
      'phone chrome: the header bar is 56px with 48px touch targets below 640px; a narrow desktop pane keeps 32px controls',
  },
}

// A Tailwind variant prefix (`sm:px-3`, `max-sm:hidden`), not an object key
// (`sm: '...'`) and not a container variant (`@sm:`, `@max-md:`).
const VIEWPORT_UTILITY =
  /(?<![@\w])(?:(?<!@)max-)?(?<!@max-)(?:2xl|sm|md|lg|xl):(?=\S)/g
const WIDTH_MEDIA = /@media[^{]*\((?:min|max)-width/g

// The Traces screen, built from this workspace package.
const tracesRoot = join(srcRoot, '../../../packages/traces-ui/src')

function walk(ext: string): string[] {
  const traces = readdirSync(tracesRoot, { recursive: true, encoding: 'utf8' })
    .filter((file) => !file.startsWith('ui/shadcn/'))
    .map((file) => relative(srcRoot, join(tracesRoot, file)))
  return [
    ...readdirSync(srcRoot, { recursive: true, encoding: 'utf8' }),
    ...traces,
  ]
    .filter((file) => file.endsWith(ext))
    .map((file) => relative(srcRoot, join(srcRoot, file)))
    .filter(
      (file) =>
        // shadcn registry components are vendored as generated; their
        // phone-vs-desktop utilities are the registry's, not the console's.
        !file.startsWith('components/shadcn/') &&
        !file.startsWith('demo/') &&
        !file.endsWith('.stories.tsx') &&
        !file.endsWith('.test.tsx'),
    )
    .sort()
}

function count(file: string, pattern: RegExp): number {
  return readFileSync(join(srcRoot, file), 'utf8').match(pattern)?.length ?? 0
}

describe('Viewport breakpoint ratchet', () => {
  it('keeps viewport utilities to the allowlisted console chrome', () => {
    const offenders: string[] = []
    for (const file of walk('.tsx')) {
      const found = count(file, VIEWPORT_UTILITY)
      const allowed = viewportAllowlist[file]
      if (!allowed && found > 0) {
        offenders.push(`${file}: ${found} viewport utilities (use @container)`)
      } else if (allowed && found > allowed.max) {
        offenders.push(`${file}: ${found} > ${allowed.max} allowed`)
      } else if (allowed && found === 0) {
        offenders.push(`${file}: allowlist entry is stale, remove it`)
      }
    }
    expect(offenders).toEqual([])
  })

  it('keeps width media queries to the allowlisted chrome stylesheets', () => {
    const offenders: string[] = []
    for (const file of walk('.css')) {
      const found = count(file, WIDTH_MEDIA)
      const allowed = cssMediaAllowlist[file]
      if (!allowed && found > 0) {
        offenders.push(`${file}: ${found} width media queries (use @container)`)
      } else if (allowed && found > allowed.max) {
        offenders.push(`${file}: ${found} > ${allowed.max} allowed`)
      }
    }
    expect(offenders).toEqual([])
  })

  it('marks every kept file as phone chrome', () => {
    const unmarked = Object.keys(viewportAllowlist).filter(
      (file) =>
        !readFileSync(join(srcRoot, file), 'utf8').includes(
          'viewport: phone chrome',
        ),
    )
    expect(unmarked).toEqual([])
  })
})
