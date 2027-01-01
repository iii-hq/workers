/*
 * A project's icon, drawn the way T3 Code draws one (`ProjectFavicon.tsx`), in
 * the project's own colour: what a person set, else the icon in its
 * repository, else letters from its name. The coloured folder is only there
 * where a person chose it.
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
import {
  observeFirstIntersection,
  observeIntersections,
} from '@/hooks/use-lazy-attachment'
import {
  foundDarkProjectIcon,
  foundProjectIcon,
  loadFoundProjectIcon,
  subscribeFoundIcons,
} from '@/lib/backend/project-found-icon'
import {
  type ProjectIconWrite,
  projectPicture,
  showProjectPicture,
  subscribeProjectPictures,
} from '@/lib/backend/project-icon'
import type { ChatProject, ProjectColor } from '@/lib/backend/projects'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { groundOf, type PictureGround } from '@/lib/picture-ground'
import { projectSymbol } from '@/lib/project-icon-options'
import { projectMonogram } from '@/lib/project-monogram'
import { cn } from '@/lib/utils'
import { ProjectDot } from './ProjectDot'
import { ProjectMonogram } from './ProjectMonogram'

type Size = 'dot' | 'swatch'

const BOX: Record<Size, string> = { dot: 'size-4', swatch: 'size-5' }

/** Only in the theme in which the picture couldn't be seen. */
const GROUND: Record<PictureGround, string> = {
  light: 'dark:bg-white dark:p-px',
  dark: 'bg-neutral-900 p-px dark:bg-transparent dark:p-0',
}

/** What drawing a project takes. */
export type IconProject = Pick<
  ChatProject,
  'id' | 'name' | 'color' | 'folders' | 'icon'
>

/** A project's mark: the icon a person set, else the automatic one. */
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
  if (!icon) {
    return (
      <AutomaticIcon
        folders={project.folders}
        name={name}
        color={color}
        size={size}
        className={className}
      />
    )
  }
  if (icon.kind === 'picture') {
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
  ofOneTheme = false,
  className,
}: {
  src: string
  name: string
  color: ProjectColor
  size: Size
  /** The project has another one for the other theme. */
  ofOneTheme?: boolean
  className?: string
}) {
  const [failed, setFailed] = useState<string | null>(null)
  const [ground, setGround] = useState<PictureGround | null>(null)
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
      onLoad={(event) =>
        setGround(ofOneTheme ? null : groundOf(event.currentTarget))
      }
      data-ground={ground ?? undefined}
      className={cn(
        'shrink-0 rounded-xs object-contain',
        ground && GROUND[ground],
        BOX[size],
        className,
      )}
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
        <Picture src={data} name={name} color={color} size={size} />
      ) : (
        <ProjectIconGlyph name={name} color={color} size={size} />
      )}
    </span>
  )
}

/** The icon in the project's repository; letters until it is there. */
function AutomaticIcon({
  folders,
  name,
  color,
  size,
  className,
}: {
  folders: readonly string[]
  name: string
  color: ProjectColor
  size: Size
  className?: string
}) {
  const frame = useRef<HTMLSpanElement>(null)
  const { projectIcons } = useKnownChatCapabilities()
  const read = () => foundProjectIcon(folders)
  const data = useSyncExternalStore(subscribeFoundIcons, read, read)
  const readDark = () => foundDarkProjectIcon(folders)
  const dark = useSyncExternalStore(subscribeFoundIcons, readDark, readDark)
  useEffect(() => {
    if (!projectIcons || !frame.current) return
    return observeIntersections(
      frame.current,
      () => void loadFoundProjectIcon(folders),
    )
  }, [folders, projectIcons])
  return (
    <span ref={frame} className={cn('inline-flex shrink-0', className)}>
      {data ? (
        // Both are there and the theme shows one, so it changes with the page.
        <>
          <Picture
            src={data}
            name={name}
            color={color}
            size={size}
            ofOneTheme={Boolean(dark)}
            className={dark ? 'dark:hidden' : undefined}
          />
          {dark ? (
            <Picture
              src={dark}
              name={name}
              color={color}
              size={size}
              ofOneTheme
              className="hidden dark:block"
            />
          ) : null}
        </>
      ) : (
        <ProjectIconGlyph name={name} color={color} size={size} />
      )}
    </span>
  )
}
