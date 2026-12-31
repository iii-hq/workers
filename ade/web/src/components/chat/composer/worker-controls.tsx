import { createContext, type ReactNode, useContext } from 'react'
import type {
  ComposerControlProps,
  ComposerControlRegistration,
} from '@/types/injectable-ui'
import { useQuietControl } from './quiet-controls'

/**
 * Injected composer controls (`host.chat.registerComposerControl`) rendered
 * for one session and split by where they sit: `project` ones go to the
 * working-directory strip, `agent` ones beside the agent picker (in the
 * Options list when the chat has none), the rest (and a placement this
 * console does not know) beside the model picker.
 */
export function composerControlNodes(
  controls: readonly ComposerControlRegistration[],
  props: ComposerControlProps,
  hasAgentPicker = true,
): { footer: ReactNode[]; project: ReactNode[]; agent: ReactNode[] } {
  const nodes = {
    footer: [] as ReactNode[],
    project: [] as ReactNode[],
    agent: [] as ReactNode[],
  }
  for (const { id, placement, label, render: Control } of controls) {
    if (placement === 'project') {
      nodes.project.push(<Control key={id} {...props} />)
    } else if (placement === 'agent' && hasAgentPicker) {
      nodes.agent.push(<Control key={id} {...props} />)
    } else {
      nodes.footer.push(
        <ComposerPickerRow key={id} label={label}>
          <FooterControl id={id} label={label} render={Control} props={props} />
        </ComposerPickerRow>,
      )
    }
  }
  return nodes
}

/** Out of the toolbar while the menu lists it, but never unmounted: it holds state. */
function FooterControl({
  id,
  label,
  render: Control,
  props,
}: Pick<ComposerControlRegistration, 'id' | 'label' | 'render'> & {
  props: ComposerControlProps
}) {
  const quiet = useQuietControl({ id, label, render: Control })
  if (!quiet) return <Control {...props} />
  return (
    <span
      data-composer-control={id}
      className="contents"
      hidden={quiet.hidden}
      onFocusCapture={quiet.keep}
      onPointerDownCapture={quiet.keep}
    >
      <Control {...props} reportAtDefault={quiet.reportAtDefault} />
    </span>
  )
}

/**
 * Where the pickers after the model are rendered: on their own (the phone
 * sheet) they are bare pills; in the Options popover's list each sits
 * beside its name.
 */
export const ComposerPickerListContext = createContext(false)

function ComposerPickerRow({
  label,
  children,
}: {
  label?: string
  children: ReactNode
}) {
  const listed = useContext(ComposerPickerListContext)
  if (!listed) return <>{children}</>
  if (!label) {
    // A control that renders null leaves its display:contents wrapper empty: no row.
    return (
      <span className="col-span-2 flex min-h-9 min-w-0 items-center has-[>[data-iii-ui]:empty]:hidden">
        {children}
      </span>
    )
  }
  return (
    <>
      <span className="text-sm text-ink-faint">{label}</span>
      <span className="flex min-h-9 min-w-0 items-center">{children}</span>
    </>
  )
}
