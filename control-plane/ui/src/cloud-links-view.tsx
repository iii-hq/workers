/** The person corrects which projects of iii cloud a project of the machine is linked to (ARCHITECTURE-empresa 6.1.6). */

import { Button, Dialog, DialogContent, DialogDescription, DialogTitle, type Host, Selector, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Plus, X } from '@iii-workers/icons'
import { useCallback, useMemo, useState } from 'react'
import { fetchCloudChoices, setFederation } from './api'
import { type CloudChoice, choiceGroups, LINKS_MAX, type LinkRow, linkRows } from './cloud-links'
import { IconButton } from './held'
import { useRead } from './live'
import { useIsPhone } from './media'
import type { ProjectSummary } from './types'

const NO_EVENTS: readonly string[] = []

export function CloudLinksDialog({ host, project, onChanged, onClose }: { host: Host; project: Pick<ProjectSummary, 'project_id' | 'name' | 'cloud'>; onChanged: () => void; onClose: () => void }) {
  const read = useCallback(() => fetchCloudChoices(host.iii), [host])
  const choices = useRead(host, 'cloud-choices', read, NO_EVENTS)
  const [added, setAdded] = useState<CloudChoice[]>([])
  const [removed, setRemoved] = useState<ReadonlySet<string>>(new Set())
  const [busy, setBusy] = useState<string | null>(null)
  const [failure, setFailure] = useState<{ headline: string; detail: string } | null>(null)
  const phone = useIsPhone()
  const rows = linkRows(project.cloud, added, removed)
  const groups = useMemo(() => choiceGroups(choices.data ?? [], rows), [choices.data, rows])
  const full = rows.length >= LINKS_MAX

  /** Each change is saved at once: taking one out and choosing it again are one click each. */
  const change = async (id: string, name: string, what: 'add' | 'remove') => {
    setBusy(id)
    setFailure(null)
    try {
      await setFederation(host.iii, { cloud_links: { [project.project_id]: { [what]: [id] } } })
      const chosen = choices.data?.find((c) => c.id === id)
      setAdded((all) => [...all.filter((c) => c.id !== id), ...(what === 'add' && chosen ? [chosen] : [])])
      setRemoved((all) => new Set([...[...all].filter((x) => x !== id), ...(what === 'remove' ? [id] : [])]))
      onChanged()
    } catch (cause) {
      setFailure({ headline: what === 'add' ? `Couldn't link ${name}` : `Couldn't unlink ${name}`, detail: errorMessage(cause) })
    } finally {
      setBusy(null)
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="cp-sh-dialog">
        <DialogTitle>{`${project.name} in iii cloud`}</DialogTitle>
        <DialogDescription>Where this project is live. Its repository finds it; choose one yourself for a fork, or when your CI sends the code.</DialogDescription>
        {rows.length > 0 ? (
          <ul className="cp-cl-links-l" aria-label="Linked projects">
            {rows.map((r: LinkRow) => (
              <li key={r.id}>
                <b>{r.name}</b>
                <span className="cp-ui-meta">{r.how}</span>
                <IconButton acts label={`Unlink ${r.name}`} size={phone ? 'touch' : 'sm'} variant="ghost" disabled={busy != null} onClick={() => void change(r.id, r.name, 'remove')}>
                  <X size={16} />
                </IconButton>
              </li>
            ))}
          </ul>
        ) : (
          <p className="cp-ui-meta">Linked to none.</p>
        )}
        <Selector
          aria-label="Link a project of iii cloud"
          value={undefined}
          groups={groups}
          onChange={(id: string) => {
            const chosen = choices.data?.find((c) => c.id === id)
            if (chosen) void change(id, chosen.name, 'add')
          }}
          triggerIcon={<Plus size={16} />}
          placeholder={busy ? 'Saving…' : 'Link another project'}
          searchPlaceholder="Name or repository"
          emptyMessage="No other project in your teams."
          loading={choices.loading}
          loadingMessage="Reading your projects…"
          disabled={busy != null || full}
          validationMessage={full ? `${LINKS_MAX} is the most one project can have.` : undefined}
        />
        {choices.error && !choices.data && (
          <StatusPanel
            variant="alert"
            role="alert"
            headline="Couldn't read your projects"
            detail={choices.error}
            action={
              <Button size="sm" variant="secondary" onClick={choices.refresh}>
                Retry
              </Button>
            }
          />
        )}
        {failure && <StatusPanel variant="alert" role="alert" headline={failure.headline} detail={failure.detail} />}
        <div className="cp-sh-actions">
          <Button variant="secondary" onClick={onClose}>
            Done
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
