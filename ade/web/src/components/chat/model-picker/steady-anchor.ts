import { Component, type RefObject } from 'react'

/**
 * The trigger as the open menu's anchor, without its label's changes. The
 * label grows and shrinks with what is picked in the menu, and a menu lined
 * up with the trigger's right edge slid along where the left one is held. So
 * the trigger is measured right before its label changes and right after
 * (`SteadyLabel`), and only that difference is taken out: the menu still
 * follows a trigger that the layout moves or resizes.
 */
export function steadyAnchor(trigger: RefObject<HTMLElement | null>) {
  let shifted: { element: HTMLElement; by: number } | null = null
  return {
    get contextElement() {
      return trigger.current ?? undefined
    },
    getBoundingClientRect: () => {
      const element = trigger.current
      if (!element) return new DOMRect()
      const rect = element.getBoundingClientRect()
      // The phone sheet and the desktop menu each have their own trigger.
      const by = shifted?.element === element ? shifted.by : 0
      return new DOMRect(rect.x + by, rect.y, rect.width, rect.height)
    },
    measure: () => {
      const element = trigger.current
      return element && { element, rect: element.getBoundingClientRect() }
    },
    /** The label changed: `before` is what `measure` said until then. */
    labelChanged: (before: ReturnType<SteadyAnchor['measure']>) => {
      if (!before || before.element !== trigger.current) return
      const { element, rect: old } = before
      const rect = element.getBoundingClientRect()
      const was = shifted?.element === element ? shifted.by : 0
      shifted = { element, by: was - (rect.right - old.right) }
    },
  }
}

interface SteadyAnchor {
  measure: () => { element: HTMLElement; rect: DOMRect } | null
}

interface SteadyLabelProps {
  anchor: ReturnType<typeof steadyAnchor>
  /** Everything that decides how wide the label is. */
  label: string
}

/**
 * Tells the anchor when the trigger's label changes, whatever changed it: a
 * pick, or a harness's models arriving later. A class, because only its
 * snapshot runs once the change is certain and before the page has it.
 */
export class SteadyLabel extends Component<SteadyLabelProps> {
  getSnapshotBeforeUpdate(before: SteadyLabelProps) {
    return before.label === this.props.label ? null : before.anchor.measure()
  }

  componentDidUpdate(
    before: SteadyLabelProps,
    _state: unknown,
    measured: ReturnType<SteadyAnchor['measure']>,
  ) {
    if (before.anchor === this.props.anchor)
      before.anchor.labelChanged(measured)
  }

  render() {
    return null
  }
}
