import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import {
  DESKTOP_LAYOUT_QUERY,
  MOBILE_LAYOUT_QUERY,
  SHEET_QUERY,
  SPLIT_LAYOUT_QUERY,
} from '@/hooks/use-media-query'

/**
 * Panel layouts respond to the pane, not the viewport (ade/skills/design-system.md,
 * "Numbers" and "Do / Don't"):
 * `@container` on the region and `@2xl:` / `@3xl:` / `@5xl:` inside. The
 * one legitimate viewport-wide switch is the console chrome's phone-vs-
 * desktop presentation (`MOBILE_LAYOUT_QUERY`): bottom sheet vs popover, the phone menu,
 * 16px inputs and 48px touch targets on phones, safe-area padding.
 *
 * This is a ratchet. A file may keep viewport utilities only while it is
 * listed here with a reason, and never more of them than it has today.
 */
const srcRoot = fileURLToPath(new URL('../', import.meta.url))

const TOUCH =
  'phone chrome: 48px touch targets and 16px text in the phone layout'
const SHEET =
  'phone chrome: bottom sheet rows at 56px/16px vs desktop popover rows'

const viewportAllowlist: Record<string, { max: number; reason: string }> = {
  'App.tsx': {
    max: 15,
    reason:
      'phone chrome: one panel at a time on phones, Home over the workspace, dialog sized against the viewport',
  },
  'components/CommandPalette.tsx': {
    max: 15,
    reason:
      'phone chrome: full-screen on phones vs a centred dialog, keyboard hints only where a keyboard is',
  },
  'components/chat/ChatSheet.tsx': {
    max: 19,
    reason:
      'phone chrome: a chat form is a bottom sheet with equal 44px actions vs a centred dialog',
  },
  'components/chat/AddProviderPanel.tsx': { max: 8, reason: SHEET },
  'components/chat/decision/DecisionSideChat.tsx': { max: 3, reason: TOUCH },
  'components/chat/background/BackgroundItemView.tsx': {
    max: 3,
    reason: 'phone chrome: two buttons across the foot of a phone’s sheet',
  },
  'components/chat/background/WorkTray.tsx': { max: 1, reason: TOUCH },
  'components/chat/checklist/ChecklistDock.tsx': { max: 3, reason: TOUCH },
  'components/chat/Composer.tsx': {
    max: 4,
    reason: 'phone chrome: the toolbar folds into the one-line phone composer',
  },
  'components/chat/CopyMessageButton.tsx': { max: 1, reason: TOUCH },
  'components/chat/DirectoryPicker.tsx': {
    max: 32,
    reason: `${SHEET} (the sheet switches at 768px, see mobileSheet)`,
  },
  'components/chat/EmptyState.tsx': { max: 11, reason: TOUCH },
  'components/chat/ModelPicker.tsx': { max: 4, reason: SHEET },
  'components/chat/JudgeSetupPill.tsx': { max: 9, reason: SHEET },
  'components/chat/NewChatDialog.tsx': {
    max: 16,
    reason:
      'phone chrome: a bottom sheet whose toolbar is two rows vs one in the dialog',
  },
  'components/chat/OpenFolderPicker.tsx': {
    max: 31,
    reason:
      'phone chrome: a full-height sheet with 48px rows vs a centred dialog',
  },
  'components/chat/ReasoningEffortSlider.tsx': { max: 1, reason: TOUCH },
  'components/chat/SessionAddonsPicker.tsx': { max: 1, reason: TOUCH },
  'components/chat/SystemPromptPicker.tsx': { max: 3, reason: TOUCH },
  'components/permissions/AlwaysPopover.tsx': { max: 3, reason: SHEET },
  'components/permissions/AskCard.tsx': { max: 2, reason: TOUCH },
  'components/permissions/AskRequest.tsx': { max: 7, reason: SHEET },
  'components/permissions/FilesystemAccessDialog.tsx': {
    max: 5,
    reason: SHEET,
  },
  'components/permissions/FullModeConfirmDialog.tsx': {
    max: 3,
    reason: 'phone chrome: stacked 48px buttons in the phone dialog',
  },
  'components/permissions/GrantsDialog.tsx': { max: 7, reason: SHEET },
  'components/permissions/NeedsYouBar.tsx': {
    max: 15,
    reason:
      'phone chrome: a panel on the bottom edge vs a card in the composer’s place',
  },
  'components/permissions/QuestionForm.tsx': {
    max: 5,
    reason:
      'phone chrome: how much of the screen the questions take over a keyboard',
  },
  'components/sidebar/ConversationRow.tsx': { max: 2, reason: SHEET },
  'components/sidebar/MenuSheetTitle.tsx': { max: 1, reason: SHEET },
  'components/engine/AddEngineDialog.tsx': { max: 5, reason: TOUCH },
  'components/engine/CloudPanel.tsx': { max: 6, reason: TOUCH },
  'components/engine/EngineOverlayCard.tsx': { max: 3, reason: TOUCH },
  'components/onboarding/OnboardingWizard.tsx': {
    max: 10,
    reason:
      'phone chrome: setup is the whole screen vs a dialog, its notices under the header vs in the corner',
  },
  'components/onboarding/SetupNotice.tsx': { max: 4, reason: TOUCH },
  'components/observer-activity/ObserverDetails.tsx': { max: 1, reason: TOUCH },
  'components/ui/ActivityMetadata.tsx': { max: 2, reason: TOUCH },
  'components/ui/ComposerPill.tsx': {
    max: 2,
    reason:
      'phone chrome: the pill is 40px/16px on touch, 32px/14px on desktop',
  },
  'components/ui/ThumbButton.tsx': { max: 4, reason: TOUCH },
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
  'components/ui/DropdownMenu.tsx': { max: 2, reason: SHEET },
  'components/ui/Input.tsx': { max: 2, reason: TOUCH },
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
  'components/workspace/PhoneBar.tsx': {
    max: 1,
    reason: 'phone chrome: the bottom bar itself',
  },
  'components/workspace/PhoneHome.tsx': {
    max: 1,
    reason: 'phone chrome: the phone Home itself',
  },
  'components/workspace/WorkspaceHeader.tsx': {
    max: 1,
    reason: 'phone chrome: the desktop menu bar, absent on a phone',
  },
  'components/workspace/pane-controls.tsx': {
    max: 5,
    reason: 'phone chrome: split handles and pane rails need a pointer',
  },
}

/** CSS files that may keep width media queries, with today's count. */
const cssMediaAllowlist: Record<string, { max: number; reason: string }> = {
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
  'components/chat/ReasoningEffortSlider.css': {
    max: 1,
    reason: 'phone chrome: one row in the popover, stacked in the phone sheet',
  },
  'components/projects/project-dialog.css': {
    max: 1,
    reason: 'phone chrome: the sheet’s side padding, left to its parts',
  },
  'pages/Workers/workers.css': {
    max: 1,
    reason:
      'phone chrome: the header bar is 56px with 48px touch targets in the phone layout; a narrow desktop pane keeps 32px controls',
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

/** A source file, less the definitions of the layout classes themselves. */
function source(file: string): string {
  return readFileSync(join(srcRoot, file), 'utf8').replace(
    /@custom-variant [\w-]+ \{\s*@media[^{]+\{/g,
    '',
  )
}

function count(file: string, pattern: RegExp): number {
  return source(file).match(pattern)?.length ?? 0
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

describe('The phone layout', () => {
  const css = readFileSync(join(srcRoot, 'index.css'), 'utf8')
  const variant = (name: string) =>
    css.match(
      new RegExp(`@custom-variant ${name} \\{\\s*@media ([^{]+?) \\{`),
    )?.[1]

  it('is the same one in the classes and in the code', () => {
    expect(variant('max-sm')).toBe(MOBILE_LAYOUT_QUERY)
    expect(variant('sm')).toBe(DESKTOP_LAYOUT_QUERY)
    expect(variant('max-md')).toBe(SHEET_QUERY)
    expect(variant('split')).toBe(SPLIT_LAYOUT_QUERY)
  })

  it('is the same one in every stylesheet', () => {
    const known = [MOBILE_LAYOUT_QUERY, DESKTOP_LAYOUT_QUERY]
    const other = Object.keys(cssMediaAllowlist).flatMap((file) =>
      [
        ...source(file)
          .replace(/ and \(\s*prefers-reduced-motion: no-preference\s*\)/g, '')
          .matchAll(/@media ([^{]*(?:min|max)-width[^{]*?) \{/g),
      ]
        .map((match) => match[1].replace(/\s+/g, ' '))
        .filter((query) => !known.includes(query))
        .map((query) => `${file}: ${query}`),
    )
    expect(other).toEqual([])
  })
})
