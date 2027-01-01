import type * as consoleUi from '@iii-dev/console-ui'

/**
 * The console's own controls. A worker's page has them from
 * `@iii-dev/console-ui`, which the console serves at runtime; the console
 * itself can't import that module and hands in the same components from its
 * source.
 */
export type DrawControls = Pick<typeof consoleUi, 'Button' | 'IconButton' | 'Input' | 'SegmentedControl' | 'Toolbar'>
