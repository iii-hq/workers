import { Button } from '@/components/shadcn/button'
import { CloudError } from '@/lib/cloud'

/** What a failed iii Cloud call says to the person. */
export function cloudErrorText(error: unknown): string {
  return error instanceof CloudError
    ? error.text
    : 'Unable to reach iii Cloud. Try again.'
}

/** Why a part of the iii Cloud panel failed, with a way to try it again. */
export function PanelAlert({
  message,
  onRetry,
}: {
  message: string
  onRetry?: () => void
}) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2 text-sm text-destructive text-pretty"
    >
      <p>{message}</p>
      {onRetry ? (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="self-start"
          onClick={onRetry}
        >
          Try again
        </Button>
      ) : null}
    </div>
  )
}
