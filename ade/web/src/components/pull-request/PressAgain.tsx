import { createPortal } from 'react-dom'

/**
 * Says that a button wants a second press: another name for the focused button
 * isn't read out everywhere. In the page itself, since a menu may hold nothing
 * but its entries. It has to be there, empty, before it says something.
 */
export const PressAgain = ({ isArmed }: { isArmed: boolean }) =>
  createPortal(
    <span role="status" className="sr-only">
      {isArmed ? 'Press again to confirm.' : ''}
    </span>,
    document.body,
  )
