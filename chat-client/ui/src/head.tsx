/** The line over the list, over a conversation and over what stands beside it: what it is, and what can be done there. */

import { DropdownMenu, DropdownMenuTrigger, IconButton, PageHeader } from '@iii-dev/console-ui'
import { ChevronLeft } from '@iii-workers/icons'
import { type ComponentProps, createContext, type ReactNode, useContext } from 'react'

/**
 * The ADE's own buttons of a pane, to divide it and to close it, stand in the header that ends at the pane's corner.
 * Null for one that does not.
 */
export const PaneContext = createContext<{ onClose?: () => void } | null>(null)

/** A button of it. */
export function HeadButton(props: ComponentProps<typeof IconButton>) {
  return <IconButton {...props} className="tc-head__button" />
}

export function Head({
  of,
  glyph,
  level: Heading = 'h2',
  title,
  marks,
  sub,
  menu,
  back,
  instead,
  children,
}: {
  /** Over the list it is a little closer. */
  of?: 'list'
  glyph?: ReactNode
  level?: 'h1' | 'h2'
  title: ReactNode
  /** After the title. */
  marks?: ReactNode
  /** The line under the title. */
  sub?: ReactNode
  /** What a press on the title opens: the content of a menu, and what it is called. */
  menu?: { label: string; content: ReactNode }
  /** On a narrow screen: to what was there before. */
  back?: { label: string; onClick: () => void }
  /** In the place of all that is said of it, as the field of the search. */
  instead?: ReactNode
  /** Its buttons. */
  children?: ReactNode
}) {
  const pane = useContext(PaneContext)
  const inside = (
    <div className="tc-head__in">
      {back ? (
        <HeadButton label={back.label} onClick={back.onClick}>
          <ChevronLeft size={22} />
        </HeadButton>
      ) : null}
      {instead ?? (
        <div className="tc-head__what">
          {glyph}
          <div className="tc-head__words">
            <Heading className="tc-head__title">
              {menu ? (
                <DropdownMenu>
                  <DropdownMenuTrigger className="tc-head__open" title={menu.label}>
                    {title}
                  </DropdownMenuTrigger>
                  {menu.content}
                </DropdownMenu>
              ) : (
                <span>{title}</span>
              )}
              {marks}
            </Heading>
            {sub ? <span className="tc-head__sub">{sub}</span> : null}
          </div>
        </div>
      )}
      {children ? <div className="tc-head__acts">{children}</div> : null}
    </div>
  )
  const looks = ['tc-head', of && `tc-head--${of}`, back && 'tc-head--back'].filter(Boolean).join(' ')
  return pane ? (
    <PageHeader className={looks} onClose={pane.onClose}>
      {inside}
    </PageHeader>
  ) : (
    <header className={looks}>{inside}</header>
  )
}
