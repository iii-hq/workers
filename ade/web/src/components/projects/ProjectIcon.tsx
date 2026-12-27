/*
 * A project's icon, drawn the way T3 Code draws one (`ProjectFavicon.tsx`), in
 * the project's own colour: what a person set, else letters from its name.
 * The coloured folder is only there where a person chose it.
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
  loadProjectPicture,
  type ProjectIconWrite,
  projectPicture,
  subscribeProjectPictures,
} from '@/lib/backend/project-icon'
import type { ChatProject, ProjectColor } from '@/lib/backend/projects'
import { projectSymbol } from '@/lib/project-icon-options'
import { projectMonogram } from '@/lib/project-monogram'
import { cn } from '@/lib/utils'
import { ProjectDot } from './ProjectDot'
import { ProjectMonogram } from './ProjectMonogram'

type Size = 'dot' | 'swatch'

const BOX: Record<Size, string> = { dot: 'size-4', swatch: 'size-5' }

type IconProject = Pick<ChatProject, 'id' | 'name' | 'color' | 'icon'>

/** A project's mark: the icon a person set, else letters from its name. */
export function ProjectIcon({
  project,
  size = 'dot',
  className,
}: {
  project: IconProject
  size?: Size
  className?: string
}) {
  const { icon, name, color } = project
  if (icon?.kind === 'picture') {
    return (
      <StoredPicture
        projectId={project.id}
        version={icon.version}
        name={name}
        color={color}
        size={size}
        className={className}
      />
    )
  }
  return (
    <ProjectIconGlyph
      icon={icon}
      name={name}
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
  project: IconProject
  picked?: ProjectIconWrite
  size?: Size
}) {
  if (!picked) return <ProjectIcon project={project} size={size} />
  if (picked.kind === 'none')
    return <ProjectIcon project={{ ...project, icon: undefined }} size={size} />
  return (
    <ProjectIconGlyph
      icon={picked}
      name={project.name}
      color={project.color}
      size={size}
    />
  )
}

/** An icon that is all there; letters from the name for what can't be drawn. */
export function ProjectIconGlyph({
  icon,
  name,
  color,
  size = 'dot',
  className,
}: {
  icon?: ProjectIconWrite
  name: string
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
        name={name}
        color={color}
        size={size}
        className={className}
      />
    )
  }
  if (icon?.kind === 'folder')
    return <ProjectDot color={color} size={size} className={className} />
  return (
    <ProjectMonogram
      text={icon?.kind === 'letters' ? icon.text : projectMonogram(name)}
      color={color}
      className={cn(BOX[size], className)}
    />
  )
}

function Picture({
  src,
  name,
  color,
  size,
  className,
}: {
  src: string
  name: string
  color: ProjectColor
  size: Size
  className?: string
}) {
  const [failed, setFailed] = useState<string | null>(null)
  if (failed === src)
    return (
      <ProjectIconGlyph
        name={name}
        color={color}
        size={size}
        className={className}
      />
    )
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
  name,
  color,
  size,
  className,
}: {
  projectId: string
  version: string
  name: string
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
    return observeFirstIntersection(
      frame.current,
      () => void loadProjectPicture(projectId, version),
    )
  }, [projectId, version, settled])
  return (
    <span ref={frame} className={cn('inline-flex shrink-0', className)}>
      {data ? (
        <Picture src={data} name={name} color={color} size={size} />
      ) : (
        <ProjectIconGlyph name={name} color={color} size={size} />
      )}
    </span>
  )
}
