import type * as React from 'react'
import type { Host, PageRenderProps } from './index.js'

/** The page's header while its body loads: give what the page itself shows, so nothing moves when it arrives. */
export interface PageFromModuleOptions {
  title: string
  icon?: React.ReactNode
  description?: React.ReactNode
  /** The class names the page puts on its own `PageShell` and `PageHeader`. */
  className?: string
  headerClassName?: string
}

/** What the body needs besides `host` and `PageRenderProps`; the script hands it over. */
type OwnProps<M extends { default: React.ComponentType<any> }> = Omit<
  React.ComponentProps<M['default']>,
  'host' | keyof PageRenderProps
>

/**
 * A page's `render` whose body is the default export of the `module` asset
 * `path`, loaded when the page first opens:
 * `pageFromModule<typeof import('./page-body')>(host, 'mywork/page-body.js', { title: 'Mywork' })`.
 * Call it once per page, in `setup`. The body receives `host` and, live, every
 * prop the component gets.
 */
export declare function pageFromModule<M extends { default: React.ComponentType<any> }>(
  host: Host,
  path: string,
  options: PageFromModuleOptions,
): React.ComponentType<PageRenderProps & OwnProps<M>>
