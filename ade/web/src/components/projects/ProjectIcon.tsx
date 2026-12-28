/*
 * A project's icon, drawn the way T3 Code draws one (`ProjectFavicon.tsx`),
 * without its letters and its own colours: a project with no icon is the
 * folder in its colour.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import {
  type CSSProperties,
  createElement,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { observeFirstIntersection } from '@/hooks/use-lazy-attachment'
import {
  type ProjectIconWrite,
  projectPicture,
  showProjectPicture,
  subscribeProjectPictures,
} from '@/lib/backend/project-icon'
import type { ChatProject, ProjectColor } from '@/lib/backend/projects'
import { projectSymbol } from '@/lib/project-icon-options'
import { cn } from '@/lib/utils'
import { ProjectDot } from './ProjectDot'

type Size = 'dot' | 'swatch'

const BOX: Record<Size, string> = { dot: 'size-4', swatch: 'size-5' }

/** A project's mark: its own icon, else the folder in its colour. */
export function ProjectIcon({
  project,
  size = 'dot',
  className,
}: {
  project: Pick<ChatProject, 'id' | 'color' | 'icon'>
  size?: Size
  className?: string
}) {
  const { icon, color } = project
  if (icon?.kind === 'picture') {
    return (
      <StoredPicture
        projectId={project.id}
        version={icon.version}
        color={color}
        size={size}
        className={className}
      />
    )
  }
  return (
    <ProjectIconGlyph
      icon={icon}
      color={color}
      size={size}
      className={className}
    />
  )
}

/** The project's mark as it will be: the icon picked, else the stored one. */
export function ProjectIconPreview({
  project,
  picked,
  size,
}: {
  project: Pick<ChatProject, 'id' | 'color' | 'icon'>
  picked?: ProjectIconWrite
  size?: Size
}) {
  return picked ? (
    <ProjectIconGlyph icon={picked} color={project.color} size={size} />
  ) : (
    <ProjectIcon project={project} size={size} />
  )
}

/** An icon that is all there, as the picker and the dialog hold it. */
export function ProjectIconGlyph({
  icon,
  color,
  size = 'dot',
  className,
}: {
  icon?: ProjectIconWrite
  color: ProjectColor
  size?: Size
  className?: string
}) {
  if (icon?.kind === 'emoji') {
    return (
      <span
        aria-hidden="true"
        data-project-icon="emoji"
        className={cn(
          'inline-flex shrink-0 items-center justify-center overflow-hidden leading-none',
          BOX[size],
          size === 'dot' ? 'text-xs' : 'text-base',
          className,
        )}
      >
        <span className="leading-none">{icon.emoji}</span>
      </span>
    )
  }
  if (icon?.kind === 'symbol') {
    const symbol = projectSymbol(icon.name)
    if (symbol) {
      return (
        <span
          aria-hidden="true"
          data-project-icon="symbol"
          style={
            {
              '--project-symbol': `var(--color-project-${color}-bottom)`,
            } as CSSProperties
          }
          className={cn(
            'project-symbol inline-flex shrink-0 items-center justify-center',
            BOX[size],
            className,
          )}
        >
          {createElement(symbol, { className: 'size-full' })}
        </span>
      )
    }
  }
  if (icon?.kind === 'picture') {
    return (
      <Picture
        src={icon.data}
        color={color}
        size={size}
        className={className}
      />
    )
  }
  return <ProjectDot color={color} size={size} className={className} />
}

function Picture({
  src,
  color,
  size,
  className,
}: {
  src: string
  color: ProjectColor
  size: Size
  className?: string
}) {
  const [failed, setFailed] = useState<string | null>(null)
  if (failed === src)
    return <ProjectDot color={color} size={size} className={className} />
  return (
    <img
      src={src}
      alt=""
      data-project-icon="picture"
      draggable={false}
      onError={() => setFailed(src)}
      className={cn('shrink-0 rounded-xs object-contain', BOX[size], className)}
    />
  )
}

/** A picture the list only names: asked for once the project is on screen. */
function StoredPicture({
  projectId,
  version,
  color,
  size,
  className,
}: {
  projectId: string
  version: string
  color: ProjectColor
  size: Size
  className?: string
}) {
  const frame = useRef<HTMLSpanElement>(null)
  const read = () => projectPicture(projectId, version)
  const data = useSyncExternalStore(subscribeProjectPictures, read, read)
  const settled = data !== undefined
  useEffect(() => {
    if (settled || !frame.current) return
    let leave = () => {}
    const stop = observeFirstIntersection(frame.current, () => {
      leave = showProjectPicture(projectId, version)
    })
    return () => {
      stop()
      leave()
    }
  }, [projectId, version, settled])
  return (
    <span ref={frame} className={cn('inline-flex shrink-0', className)}>
      {data ? (
        <Picture src={data} color={color} size={size} />
      ) : (
        <ProjectDot color={color} size={size} />
      )}
    </span>
  )
}
