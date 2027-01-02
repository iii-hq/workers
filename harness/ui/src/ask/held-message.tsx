import type { ReactNode } from 'react'
import type { HeldMessageView, HeldText } from '../lib/held-message'

/** Every word in a frame of its own: plain text, so no link, picture or button. A long one scrolls. */
function Words({ message, label }: { message: HeldText; label: string }) {
  const { body, whole, characters, unseen } = message
  const count = (n: number) => n.toLocaleString('en-US')
  return (
    <>
      {body ? (
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the keyboard scrolls a long message
        <section className="harness-ui-ask-held-body" aria-label={label} tabIndex={0} dir="auto">
          {body}
        </section>
      ) : null}
      {whole ? null : (
        <p className="harness-ui-ask-held-line" role="note">
          {unseen
            ? "The message has characters that aren't shown. "
            : body && characters && characters > body.length
              ? `This is the first part: ${count(body.length)} of ${count(characters)} characters. `
              : 'The whole message is not here. '}
          It can only be delivered when all of it is shown.
        </p>
      )}
    </>
  )
}

const Line = ({ children }: { children: ReactNode }) => <p className="harness-ui-ask-held-line">{children}</p>

/** A message from another conversation, above the question whether it is delivered: who wrote it, its
 *  words, and those of every message that gets the same answer. */
export function HeldMessage({ message }: { message: HeldMessageView }) {
  const { from, folder, unverified, reason, behind } = message
  const other = (
    <>
      “<bdi>{from}</bdi>”
    </>
  )
  return (
    <div className="harness-ui-ask-held">
      <Line>
        {unverified ? 'Says it is from' : 'From'} {other}
        {folder ? (
          <>
            {' '}
            in <bdi>{folder}</bdi>
          </>
        ) : null}
      </Line>
      <Words message={message} label="The message" />
      {behind.length ? (
        <Line>
          {behind.length === 1 ? 'One more message gets' : `${behind.length} more messages get`} the same answer:
        </Line>
      ) : null}
      {behind.map((row, index) => (
        <div className="harness-ui-ask-held" key={`${index}:${row.body}`}>
          <Line>
            {row.fromHere
              ? row.unverified
                ? 'Says it is from this chat to'
                : 'From this chat to'
              : row.unverified
                ? 'Says it is from'
                : 'From'}{' '}
            {other}
          </Line>
          <Words message={row} label={`Message ${index + 2}`} />
        </div>
      ))}
      {reason ? <p className="harness-ui-ask-note">{reason}</p> : null}
      {message.waiting === 'unreadable' ? <Line>The waiting messages could not be read.</Line> : null}
      {message.waiting === 'unlisted' && message.whole ? (
        <Line>Deliver also lets through anything else that waits between these two chats.</Line>
      ) : null}
    </div>
  )
}
