/** Runs what has the same key one after the other, in the order it was asked. */
export function chainByKey() {
  const tails = new Map<string, Promise<unknown>>()
  return <Result>(key: string, run: () => Promise<Result>): Promise<Result> => {
    const before = tails.get(key)
    const result = before ? before.then(run, run) : run()
    tails.set(key, result)
    const done = () => {
      if (tails.get(key) === result) tails.delete(key)
    }
    result.then(done, done)
    return result
  }
}
