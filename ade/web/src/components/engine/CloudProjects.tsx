import { ExternalLink, Globe } from '@iii-workers/icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { buttonVariants } from '@/components/shadcn/button'
import { DotMatrix } from '@/components/ui/DotMatrix'
import {
  type CloudProject,
  cloud,
  environmentStateLabel,
  projectEnvironments,
  projectUrl,
} from '@/lib/cloud'
import { cn } from '@/lib/utils'
import { cloudErrorText, PanelAlert } from './PanelAlert'

/**
 * The team's projects, under its computers. A project is an app deployed on
 * iii Cloud, with no engine address to connect to, so each one links to its
 * page there. Without this list, a person who signs in to find a project
 * sees only computers and takes the rest for lost.
 */
export function CloudProjects({
  teamId,
  teamSlug,
  cloudUrl,
}: {
  teamId: string
  teamSlug?: string
  cloudUrl?: string
}) {
  const id = useId()
  const [projects, setProjects] = useState<CloudProject[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const mounted = useRef(true)

  const read = useCallback(async () => {
    setError(null)
    try {
      const found = await cloud.projects(teamId)
      if (mounted.current) setProjects(found)
    } catch (e) {
      if (mounted.current) setError(cloudErrorText(e))
    }
  }, [teamId])

  useEffect(() => {
    mounted.current = true
    void read()
    return () => {
      mounted.current = false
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
        <p className="text-xs text-ink-faint text-pretty">
          Deployed apps. They open in iii Cloud, not as an engine.
        </p>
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
              {cloudUrl && teamSlug ? (
                <a
                  href={projectUrl(cloudUrl, teamSlug, p)}
                  target="_blank"
                  rel="noopener noreferrer"
                  aria-label={`View ${p.name} in iii Cloud`}
                  className={cn(
                    buttonVariants({ variant: 'secondary', size: 'sm' }),
                  )}
                >
                  <ExternalLink aria-hidden className="size-4" />
                  View
                </a>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
