import { T, useGT } from 'gt-react'
import { useMemo } from 'react'
import { FunctionAllowlistTree } from '@/components/permissions/FunctionAllowlistTree'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { useFunctionsCatalog } from '@/hooks/use-functions-catalog'
import { useShownLanguage } from '@/i18n/language'
import { getDefaultBackend } from '@/lib/backend'
import { filterAllowlistCandidates } from '@/lib/permissions/allowlist-filter'

/** The functions Auto mode runs without asking. */
export function AllowlistDialog({
  open,
  onOpenChange,
  allowlist,
  onAdd,
  onRemove,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  allowlist: readonly string[]
  onAdd: (functionId: string) => void
  onRemove: (functionId: string) => void
}) {
  const gt = useGT()
  const language = useShownLanguage()
  const allowlistSet = useMemo(() => new Set(allowlist), [allowlist])
  const { functionEntries } = useFunctionsCatalog(getDefaultBackend().id)
  const candidates = useMemo(
    () => filterAllowlistCandidates(functionEntries),
    [functionEntries],
  )
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        lang={language}
        className="flex max-h-[80dvh] flex-col overflow-hidden [--dialog-max-width:36rem]"
      >
        <DialogHeader>
          <DialogTitle>{gt`Auto-mode allowlist`}</DialogTitle>
          <DialogDescription>
            <T>
              Auto mode runs these without asking, in new chats and every
              namespace.
            </T>
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-70 flex-1 overflow-y-auto overscroll-contain rounded-xl border border-border p-2">
          <FunctionAllowlistTree
            functions={candidates}
            allowlist={allowlistSet}
            onAdd={onAdd}
            onRemove={onRemove}
            emptyHint={gt`Functions are still loading.`}
          />
        </div>
        <DialogFooter>
          <Button type="button" onClick={() => onOpenChange(false)}>
            <T>Done</T>
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
