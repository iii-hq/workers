/** Where a call's response would be, once its output was removed. */
export function RemovedOutputNote({ note }: { note: string }) {
  return (
    <p
      className="px-3 pb-3 font-inter text-body text-ink-faint"
      data-function-output-removed=""
    >
      {note}
    </p>
  )
}
