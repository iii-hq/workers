import { Settings } from '@iii-workers/icons'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import type { SettingsSearchField } from '@/pages/Configuration/lib/settings-search'
import type { PaletteEntry } from './sources'

/** A section's bare heading sets nothing, and setup is an action already:
 *  either would stand above what "provider" or "setup" is typed for. */
const isRow = ({ key, trail, description }: SettingsSearchField) =>
  key !== 'setup' && (trail.length > 0 || description !== undefined)

/** The rows of Settings › General; choosing one scrolls to it and marks it. */
export function settingEntries(
  fields: readonly SettingsSearchField[],
): PaletteEntry[] {
  return fields.filter(isRow).map((field) => ({
    id: `setting:${field.key}`,
    kind: 'setting',
    title: field.label,
    detail: field.description,
    meta: field.trail.join(' › ') || undefined,
    keywords: [...field.trail, ...(field.keywords ?? []), 'settings'],
    icon: Settings,
    run: () =>
      openGeneralSettingsRow(
        [field.anchor, field.fallbackAnchor].filter(
          (anchor): anchor is string => anchor !== undefined,
        ),
      ),
  }))
}
