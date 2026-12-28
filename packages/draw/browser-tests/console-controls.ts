/** The console's own controls, which its import map serves to a worker's page
 * at runtime: for the tests they come from its source. `open.ts` puts this in
 * the place of `@iii-dev/console-ui`. */

// @ts-nocheck: `@` is ade/web/src, which is checked there
export { Button } from '@/components/ui/Button'
export { Dialog, DialogContent, DialogTitle } from '@/components/ui/Dialog'
export { IconButton } from '@/components/ui/IconButton'
export { Input } from '@/components/ui/Input'
export { SegmentedControl } from '@/components/ui/ModeToggle'
export { Toolbar } from '@/components/ui/Toolbar'
