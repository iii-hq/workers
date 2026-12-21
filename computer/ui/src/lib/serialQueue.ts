/**
 * Runs tasks one after another, each starting once the one before has
 * settled. A task that fails is reported and the queue goes on.
 *
 * The page sends every `computer::act` through one: the worker runs each
 * call on its own task, so two acts sent together can reach the desktop in
 * either order (a backspace after the letter typed to replace it, an Enter
 * before its line).
 */
export function createSerialQueue(
  onError: (err: unknown) => void,
): (task: () => Promise<unknown>) => void {
  let tail: Promise<void> = Promise.resolve()
  return (task) => {
    tail = tail.then(task).then(() => undefined, onError)
  }
}
