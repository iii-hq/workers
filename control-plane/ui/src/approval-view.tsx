import { type Ask } from './approval'

/** "wants to delete loja-api/testes/dist, with everything in it". Never cut: what is approved is read whole. */
export function AskWords({ ask }: { ask: Ask }) {
  return ask.words ? (
    <>
      wants to <span className="cp-ap-w">{ask.words}</span>
    </>
  ) : (
    <>
      wants to call <code>{ask.fn}</code>
      {ask.args && <code className="cp-ap-args">{ask.args}</code>}
    </>
  )
}
