import { Laptop } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { SignInHead } from './SignInHead'

/** What the last look at a model server on this machine found. */
export interface LocalServerStatus {
  checking: boolean
  /** Models it lists; none means no server answered. */
  models: number
  error?: string
}

/**
 * A provider that is a model server on this machine (llama.cpp, Ollama):
 * nothing to sign in to, so what matters is whether it answers. The server
 * is the person's to start; Check again looks for it.
 */
export function LocalServer({
  name,
  status: { checking, models, error },
  onCheck,
}: {
  name: string
  status: LocalServerStatus
  onCheck: () => void
}) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const running = models > 0
  return (
    <section
      aria-label="Local server"
      className="flex flex-col gap-3 font-inter text-sm text-ink"
    >
      <SignInHead
        icon={Laptop}
        title="Local server"
        state={
          checking
            ? { kind: 'busy', label: 'Checking…' }
            : running
              ? {
                  kind: 'ok',
                  label: `Running · ${models} ${models === 1 ? 'model' : 'models'}`,
                }
              : { kind: 'needed', label: 'No models found' }
        }
      />
      <p className="text-pretty text-ink-faint">
        {running
          ? `${name} runs its models on this machine, at no cost per request.`
          : `Start the ${name} server on this machine and load a model in it, then check again. If it listens somewhere else, set the API endpoint below.`}
      </p>
      {error && !checking ? (
        <p role="alert" className="text-pretty wrap-anywhere text-alert">
          {error}
        </p>
      ) : null}
      <Button
        variant={running ? 'secondary' : 'default'}
        size={phone ? 'touch' : 'lg'}
        disabled={checking}
        aria-busy={checking}
        onClick={onCheck}
        className={phone ? undefined : 'self-start'}
      >
        Check again
      </Button>
    </section>
  )
}
