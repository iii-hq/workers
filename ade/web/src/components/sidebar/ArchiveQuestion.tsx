import { ConfirmDialog } from '@/components/ui/ConfirmDialog'

/** Asked before a chat that waits for the person is archived. */
export function ArchiveQuestion({
  waiting,
  count,
  onClose,
  onConfirm,
}: {
  /** Those that wait; `null`: nothing is asked. */
  waiting: readonly { title: string }[] | null
  /** How many are archived on a yes, the others that go along counted in. */
  count: number
  onClose: () => void
  onConfirm: () => void
}) {
  return (
    <ConfirmDialog
      open={waiting !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      title={
        count > 1
          ? `Archive ${count} chats?`
          : 'Archive a chat that waits for you?'
      }
      description={
        <>
          {waiting?.map(({ title }) => `“${title}”`).join(', ')}{' '}
          {(waiting?.length ?? 0) > 1
            ? 'ask for an answer or an approval. Their questions stay open, and Archived shows that they wait.'
            : 'asks for an answer or an approval. Its question stays open, and Archived shows that it waits.'}
        </>
      }
      confirmLabel="Archive"
      onConfirm={onConfirm}
    />
  )
}
