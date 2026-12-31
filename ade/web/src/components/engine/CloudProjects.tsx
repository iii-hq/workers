import { Globe } from '@iii-workers/icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { DotMatrix } from '@/components/ui/DotMatrix'
import {
  type CloudProject,
  cloud,
  environmentStateLabel,
  projectEnvironments,
} from '@/lib/cloud'
import { cloudErrorText, PanelAlert } from './PanelAlert'

/**
 * The team's projects, under its computers. iii Cloud keeps a project's
 * engine private and gives no address for it, so a row has no action yet:
 * it says the project is there, and the line above says why it can't be added.
 */
export function CloudProjects({ teamId }: { teamId: string }) {
  const id = useId()
  const [projects, setProjects] = useState<CloudProject[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  // Only the newest read counts; closing the panel makes every one old.
  const newest = useRef(0)

  const read = useCallback(async () => {
    const mine = ++newest.current
    setError(null)
    try {
      const found = await cloud.projects(teamId)
      if (newest.current === mine) setProjects(found)
    } catch (e) {
      if (newest.current === mine) setError(cloudErrorText(e))
    }
  }, [teamId])

  useEffect(() => {
    void read()
    return () => {
      newest.current++
    }
  }, [read])

  return (
    <section
      data-cloud-projects
      aria-labelledby={id}
      className="flex flex-col gap-2"
    >
      <div className="flex flex-col gap-0.5">
        <h3 id={id} className="text-body font-medium text-ink">
          Projects
        </h3>
        {projects?.length ? (
          <p className="text-xs text-ink-faint text-pretty">
            You can’t connect to a project’s engine yet.
          </p>
        ) : null}
      </div>
      {error ? (
        <PanelAlert message={error} onRetry={() => void read()} />
      ) : projects === null ? (
        <div className="flex items-center gap-2 text-sm text-ink-faint">
          <DotMatrix activity="thinking" />
          Loading projects
        </div>
      ) : projects.length === 0 ? (
        <p className="text-sm text-ink-faint">No projects yet.</p>
      ) : (
        <ul aria-labelledby={id} className="flex flex-col gap-1">
          {projects.map((p) => (
            <li
              key={p.id}
              data-cloud-project={p.id}
              className="flex min-h-11 items-center gap-3 rounded-md px-2 py-1.5"
            >
              <Globe aria-hidden className="size-4 shrink-0 text-ink-faint" />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm text-ink">{p.name}</span>
                <span className="text-xs text-ink-faint wrap-anywhere">
                  {projectEnvironments(p)
                    .map((e) => `${e.name}: ${environmentStateLabel(e)}`)
                    .join(' · ') || 'No environments yet'}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
