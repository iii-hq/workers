import Queue

/-! Asks the model what the real store did: see `queue.trace`, and who writes it in `store.rs`. -/

open Queue

/-- The clock stands still, and the one delay of the trace is longer than it. -/
def now : Nat := 0

def show_ (jobs : List Job) : String :=
  " ".intercalate (jobs.map fun job =>
    s!"{job.id}:{job.attempts}{if job.readyAt > now then "+" else ""}")

def events : List String → Option (List Event)
  | ["enqueue", id] => do pure [.commit (.enqueue (← id.toNat?) now)]
  | ["dequeue"] => some [.commit (.dequeue now)]
  | ["ack", id] => do pure [.commit (.ack (← id.toNat?))]
  | ["nack", id, retries, first] =>
    do pure [.commit (.nack (← id.toNat?) (← retries.toNat?) (← first.toNat?) now)]
  | ["requeue", id] => do pure [.commit (.requeue (← id.toNat?) now)]
  | ["redrive", id] => do pure [.commit (.redrive (← id.toNat?) now)]
  | ["discard", id] => do pure [.commit (.discard (← id.toNat?))]
  | ["failed"] => some [.failed]
  | ["compact"] => some [.copy, .write]
  | ["killed", "2"] => some [.copy, .write, .killed now]
  | ["killed", _] => some [.copy, .killed now]
  | _ => none

/-- A compaction removes the journals that the new file covers. -/
def tidy (world : World) : World := world.event (.remove world.disk.snapshot.number)

def main (args : List String) : IO UInt32 := do
  let mut world : World := {}
  let mut line := 0
  for text in ← IO.FS.lines args.head! do
    line := line + 1
    let parts := (text.splitOn " | ").map fun part => part.trimAscii.toString
    let some did := events ((parts.head!.splitOn " ")) | throw (.userError s!"line {line}: {text}")
    world := tidy (world.run did)
    let store := world.live.store
    let is := [show_ store.waiting, show_ store.inFlight, show_ store.dead]
    -- An empty place at the end of a line has no blank after it.
    let was := ((text ++ " ").splitOn "|").tail.map fun part => part.trimAscii.toString
    if is != was then
      IO.eprintln s!"line {line}: the store did\n  {text}\nand the proven model has\n  {" | ".intercalate is}"
      return 1
  if line < 1000 then throw (.userError "that is no trace")
  IO.println s!"the store did what the proven model does, {line} steps long"
  return 0
