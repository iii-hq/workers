/* How this pane shows its diffs. The layout is the person's setting, the
   same in every diff of the console, so changing it here changes it there.
   Hiding whitespace is as the setting says, and can differ in this pane until
   it is loaded anew or the setting changes: nothing stays hidden out of a
   choice nobody remembers. The rest belongs to the pane. */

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
export type PaneDiffOptions = Partial<Omit<DiffOptions, 'diffStyle' | 'hideWhitespace'>>

const DEFAULTS = { wordWrap: true, wordDiffs: true, expandUnchanged: false }

/** What was chosen here about whitespace, and what the setting was then. */
export interface OwnWhitespace {
  hide: boolean
  setting: boolean
}

export function mergeDiffOptions(
  pane: PaneDiffOptions,
  prefs: DiffPrefs,
  own: OwnWhitespace | null = null,
): DiffOptions {
  const setting = prefs.diffIgnoreWhitespace
  return {
    ...DEFAULTS,
    ...pane,
    diffStyle: prefs.diffLayout === 'split' ? 'split' : 'unified',
    hideWhitespace: own?.setting === setting ? own.hide : setting,
  }
}

/** A pane stored before the layout was a setting: its split view becomes the
    setting, unless this device has one. What it stored about whitespace is
    over with the reload. */
export function restoredDiffOptions(stored: Partial<DiffOptions>): PaneDiffOptions {
  const { diffStyle, hideWhitespace: _, ...pane } = stored
  if (diffStyle === 'split' && !isDiffPrefSet('diffLayout')) writeDiffPrefs({ diffLayout: 'split' })
  return pane
}

export function useDiffOptions() {
  const [prefs, setPrefs] = useDiffPrefs()
  const [pane, setPane] = useState<PaneDiffOptions>({})
  const [own, setOwn] = useState<OwnWhitespace | null>(null)
  const options = useMemo(() => mergeDiffOptions(pane, prefs, own), [pane, prefs, own])
  const setting = prefs.diffIgnoreWhitespace
  const change = useCallback(
    ({ diffStyle, hideWhitespace, ...patch }: Partial<DiffOptions>) => {
      if (diffStyle) setPrefs({ diffLayout: diffStyle === 'split' ? 'split' : 'stacked' })
      if (hideWhitespace !== undefined) setOwn({ hide: hideWhitespace, setting })
      setPane((current) => ({ ...current, ...patch }))
    },
    [setPrefs, setting],
  )
  return { options, change, pane, setPane }
}
