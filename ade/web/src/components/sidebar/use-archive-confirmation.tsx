import { useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'

/** A chat that asks for something keeps its question even in the archive. */
export function useArchiveConfirmation(archive: (id: string) => void) {
  const [asking, setAsking] = useState<{ id: string; title: string } | null>(
    null,
  )
  return {
    ask: (id: string, title: string) => setAsking({ id, title }),
    dialog: (
      <ConfirmDialog
        open={asking !== null}
        onOpenChange={(open) => {
          if (!open) setAsking(null)
        }}
        title="Archive a chat that waits for you?"
        description={
          <>
            “{asking?.title}” asks for an answer or an approval. Its question
            stays open, and Archived shows that it waits.
          </>
        }
        confirmLabel="Archive"
        onConfirm={() => {
          if (asking) archive(asking.id)
        }}
      />
    ),
  }
}
