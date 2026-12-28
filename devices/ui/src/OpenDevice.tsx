import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  EmptyState,
  List,
  ListGroup,
  ListGroupLabel,
  ListItem,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Smartphone } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { type DevicesApi, type Model, type Models, type Source, system } from './api'

/** What the sources have. Choosing one asks for it and closes the dialog. */
export function OpenDevice({
  api,
  sources,
  open,
  onOpenChange,
  onAsked,
}: {
  api: DevicesApi
  sources: Source[]
  open: boolean
  onOpenChange: (open: boolean) => void
  onAsked: () => void
}) {
  const [found, setFound] = useState<Models | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!open) return
    let closed = false
    setFound(null)
    setError(null)
    api.models().then(
      (models) => !closed && setFound(models),
      (err) => !closed && setError(errorMessage(err)),
    )
    return () => {
      closed = true
    }
  }, [api, open])

  const ask = async (model: Model) => {
    setBusy(true)
    setError(null)
    try {
      await api.open(model.source, model.model)
      onAsked()
      onOpenChange(false)
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  const nameOf = (id: string) => sources.find((p) => p.id === id)?.name ?? id
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="devices-ui-open">
        <DialogTitle>Open a device</DialogTitle>
        <DialogDescription>
          You get a fresh one. When you give it back, it is deleted with all that is on it.
        </DialogDescription>
        {error ? <StatusPanel variant="alert" role="alert" headline={error} /> : null}
        {found?.problems.map((problem) => (
          <StatusPanel key={problem.source} variant="warn" headline={nameOf(problem.source)} detail={problem.why} />
        ))}
        <div className="devices-ui-models" aria-busy={!found && !error}>
          {!found && !error ? (
            <>
              <Skeleton className="devices-ui-row" />
              <Skeleton className="devices-ui-row" />
              <Skeleton className="devices-ui-row" />
            </>
          ) : null}
          {found && found.models.length === 0 && found.problems.length === 0 ? (
            <EmptyState
              compact
              icon={Smartphone}
              title="Nothing to open"
              description="The pool has no iOS or Android version installed."
            />
          ) : null}
          <List>
            {sources
              .map((source) => ({ source, models: found?.models.filter((m) => m.source === source.id) ?? [] }))
              .filter(({ models }) => models.length > 0)
              .map(({ source, models }) => (
                <ListGroup key={source.id}>
                  <ListGroupLabel>{source.name}</ListGroupLabel>
                  {models.map((model) => (
                    <ListItem
                      key={`${model.platform}/${model.model}`}
                      leading={<Smartphone size={16} aria-hidden />}
                      label={model.model}
                      description={system(model.platform, model.version)}
                      disabled={busy}
                      onClick={() => void ask(model)}
                    />
                  ))}
                </ListGroup>
              ))}
          </List>
        </div>
        <div className="devices-ui-actions">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
