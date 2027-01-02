/**
 * Widths of the workspace panes, as `--panel-grow` on each pane's element.
 * `index.css` registers the variable as not inherited. An inherited one would
 * restyle everything inside the pane at each change.
 */

import { paneRoot } from '@/lib/pane-focus'

/** ×1000: flex-grow sums below 1 only distribute that fraction of the free
    space. Scaling keeps the ratios AND fills the row. */
export const paneGrow = (fraction: number): number => fraction * 1000

/** Show widths at once, without a render: `fractions` belong to `paneIds`. */
export function setPaneWidths(
  paneIds: readonly string[],
  fractions: readonly number[],
): void {
  paneIds.forEach((paneId, index) => {
    paneRoot(paneId)?.style.setProperty(
      '--panel-grow',
      String(paneGrow(fractions[index])),
    )
  })
}
