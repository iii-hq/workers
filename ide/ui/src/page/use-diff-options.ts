/* How this pane shows its diffs. The layout is the person's setting, the
   same in every diff of the console, so changing it here changes it there.
   Hiding whitespace starts as the setting says and can differ in this pane.
   The rest belongs to the pane. */

import { type DiffPrefs, isDiffPrefSet, useDiffPrefs, writeDiffPrefs } from '@iii-workers/editor-prefs'
import { useCallback, useMemo, useState } from 'react'

export interface DiffOptions {
  diffStyle: 'unified' | 'split'
  wordWrap: boolean
  wordDiffs: boolean
  hideWhitespace: boolean
  expandUnchanged: boolean
}

/** What a pane keeps: its own choices only. */
export type PaneDiffOptions = Partial<Omit<DiffOptions, 'diffStyle'>>

const DEFAULTS = { wordWrap: true, wordDiffs: true, expandUnchanged: false }

export function mergeDiffOptions(pane: PaneDiffOptions, prefs: DiffPrefs): DiffOptions {
  return {
    ...DEFAULTS,
    ...pane,
    diffStyle: prefs.diffLayout === 'split' ? 'split' : 'unified',
    hideWhitespace: pane.hideWhitespace ?? prefs.diffIgnoreWhitespace,
  }
}

/** A pane stored before the layout was a setting: its split view becomes the
    setting, unless this device has one. Such a pane, and only that, has a
    layout stored; it also stored "whitespace shown" without anybody choosing
    it, so there only "hidden" counts. */
export function restoredDiffOptions(stored: Partial<DiffOptions>): PaneDiffOptions {
  const { diffStyle, ...pane } = stored
  if (diffStyle === undefined) return pane
  if (diffStyle === 'split' && !isDiffPrefSet('diffLayout')) writeDiffPrefs({ diffLayout: 'split' })
  if (!pane.hideWhitespace) delete pane.hideWhitespace
  return pane
}

export function useDiffOptions() {
  const [prefs, setPrefs] = useDiffPrefs()
  const [pane, setPane] = useState<PaneDiffOptions>({})
  const options = useMemo(() => mergeDiffOptions(pane, prefs), [pane, prefs])
  const change = useCallback(
    ({ diffStyle, ...patch }: Partial<DiffOptions>) => {
      if (diffStyle) setPrefs({ diffLayout: diffStyle === 'split' ? 'split' : 'stacked' })
      setPane((current) => ({ ...current, ...patch }))
    },
    [setPrefs],
  )
  return { options, change, pane, setPane }
}
