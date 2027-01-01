/-!
# What the queue promises

The store of `src/store.rs`: every message that was taken is in exactly one place, until it is
delivered or the user discards it, whatever fails and whenever the worker is killed.

Each queue is on its own, so this is one of them. What a message holds doesn't matter here: a job is
its id, how often it failed, and when it may go. The clock is a number that each step is given, and
nothing is asked of it: it may stand still, or jump back.

`store.rs` has a test that lets messages come, fail, end and come back at random, with restarts
between, and writes down where the real store has each of them: `queue.trace`. `Check.lean` asks this
model the same.

What is not promised: a disk that loses what it took (the store leaves it to the system to bring it
there, so a machine that loses power can lose the last moment), and that a message is delivered only
once: a worker that is killed while it runs is asked again.
-/

namespace Queue

structure Job where
  id : Nat
  attempts : Nat
  readyAt : Nat
deriving DecidableEq

structure Store where
  waiting : List Job := []
  inFlight : List Job := []
  dead : List Job := []
  /-- The ids that were delivered, and those that the user discarded. The real store only counts
  them: they are here to speak of them. -/
  delivered : List Nat := []
  discarded : List Nat := []

/-- Takes the first one that `is`. -/
def take (is : Job → Bool) : List Job → Option (Job × List Job)
  | [] => none
  | job :: rest =>
    if is job then some (job, rest)
    else (take is rest).map fun (found, others) => (found, job :: others)

def backoff (first attempts : Nat) : Nat := first * 2 ^ (attempts - 1)

/-- One transition. What is given of the clock and of ids is what the real store writes down. -/
inductive Step where
  /-- The id is a new one. -/
  | enqueue (id now : Nat)
  | dequeue (now : Nat)
  | ack (id : Nat)
  | nack (id retries first now : Nat)
  /-- Back to the front of the line, as it was: its worker stops. -/
  | requeue (id now : Nat)
  | redrive (id now : Nat)
  | discard (id : Nat)
  /-- The worker begins again, with what the last one left. -/
  | restart (now : Nat)

def Store.step (store : Store) : Step → Store
  | .enqueue id now => { store with waiting := store.waiting ++ [⟨id, 0, now⟩] }
  | .dequeue now =>
    match take (·.readyAt ≤ now) store.waiting with
    | some (job, rest) => { store with waiting := rest, inFlight := store.inFlight ++ [job] }
    | none => store
  | .ack id =>
    match take (·.id == id) store.inFlight with
    | some (_, rest) => { store with inFlight := rest, delivered := id :: store.delivered }
    | none => store
  | .nack id retries first now =>
    match take (·.id == id) store.inFlight with
    | some (job, rest) =>
      let attempts := job.attempts + 1
      if attempts < retries then
        { store with
          inFlight := rest
          waiting := store.waiting ++ [⟨job.id, attempts, now + backoff first attempts⟩] }
      else { store with inFlight := rest, dead := store.dead ++ [{ job with attempts }] }
    | none => store
  | .requeue id now =>
    match take (·.id == id) store.inFlight with
    | some (job, rest) =>
      { store with inFlight := rest, waiting := { job with readyAt := now } :: store.waiting }
    | none => store
  | .redrive id now =>
    match take (·.id == id) store.dead with
    | some (job, rest) =>
      { store with dead := rest, waiting := store.waiting ++ [⟨job.id, 0, now⟩] }
    | none => store
  | .discard id =>
    match take (·.id == id) store.dead with
    | some (_, rest) => { store with dead := rest, discarded := id :: store.discarded }
    | none => store
  | .restart now =>
    { store with
      inFlight := []
      waiting := store.inFlight.map (fun job => { job with readyAt := now }) ++ store.waiting }

def Store.run (store : Store) (steps : List Step) : Store :=
  steps.foldl Store.step store

def sent : List Step → List Nat
  | [] => []
  | .enqueue id _ :: rest => id :: sent rest
  | _ :: rest => sent rest

/-! ## One place for each message -/

def ids (jobs : List Job) : List Nat := jobs.map (·.id)

/-- Every id that the store knows of, as often as it is anywhere. -/
def Store.everywhere (store : Store) : List Nat :=
  ids store.waiting ++ ids store.inFlight ++ ids store.dead ++ store.delivered ++ store.discarded

theorem take_is {is : Job → Bool} {jobs rest : List Job} {job : Job}
    (found : take is jobs = some (job, rest)) :
    is job = true ∧ ∀ id, (ids jobs).count id = (if job.id = id then 1 else 0) + (ids rest).count id := by
  induction jobs generalizing job rest with
  | nil => simp [take] at found
  | cons first others ih =>
    simp only [take] at found
    split at found
    · rename_i yes
      simp only [Option.some.injEq, Prod.mk.injEq] at found
      obtain ⟨rfl, rfl⟩ := found
      refine ⟨yes, fun id => ?_⟩
      simp only [ids, List.map_cons, List.count_cons, beq_iff_eq]
      omega
    · simp only [Option.map_eq_some_iff, Prod.mk.injEq, Prod.exists] at found
      obtain ⟨one, left, isIt, rfl, rfl⟩ := found
      obtain ⟨yes, count⟩ := ih isIt
      refine ⟨yes, fun id => ?_⟩
      have := count id
      simp only [ids, List.map_cons, List.count_cons, beq_iff_eq] at this ⊢
      omega

theorem ids_ready (jobs : List Job) (now : Nat) :
    ids (jobs.map fun job => { job with readyAt := now }) = ids jobs := by
  simp [ids, Function.comp_def]

/-- A step moves messages, and the only new one is the one that is sent. -/
theorem step_moves (store : Store) (step : Step) (id : Nat) :
    (store.step step).everywhere.count id = store.everywhere.count id + (sent [step]).count id := by
  cases step with
  | enqueue new now =>
    simp only [Store.step, Store.everywhere, sent, ids, List.map_append, List.map_cons, List.map_nil,
      List.count_append]
    omega
  | dequeue now =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      simp only [Store.everywhere, sent, ids, List.map_append, List.map_cons, List.map_nil,
        List.count_append, List.count_cons, List.count_nil, beq_iff_eq] at this ⊢
      omega
    · simp [sent]
  | ack gone =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      have same : job.id = gone := by simpa using (take_is found).1
      simp only [Store.everywhere, sent, ids, List.count_append, List.count_cons, List.count_nil,
        beq_iff_eq, same] at this ⊢
      omega
    · simp [sent]
  | nack gone retries first now =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      split <;>
        (simp only [Store.everywhere, sent, ids, List.map_append, List.map_cons, List.map_nil,
          List.count_append, List.count_cons, List.count_nil, beq_iff_eq] at this ⊢
         omega)
    · simp [sent]
  | requeue gone now =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      simp only [Store.everywhere, sent, ids, List.map_cons, List.count_append, List.count_cons,
        List.count_nil, beq_iff_eq] at this ⊢
      omega
    · simp [sent]
  | redrive gone now =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      simp only [Store.everywhere, sent, ids, List.map_append, List.map_cons, List.map_nil,
        List.count_append, List.count_cons, List.count_nil, beq_iff_eq] at this ⊢
      omega
    · simp [sent]
  | discard gone =>
    simp only [Store.step]
    split
    · rename_i job rest found
      have := (take_is found).2 id
      have same : job.id = gone := by simpa using (take_is found).1
      simp only [Store.everywhere, sent, ids, List.count_append, List.count_cons, List.count_nil,
        beq_iff_eq, same] at this ⊢
      omega
    · simp [sent]
  | restart now =>
    have ready := ids_ready store.inFlight now
    have split_ : ∀ a b : List Job, ids (a ++ b) = ids a ++ ids b := by simp [ids]
    simp only [Store.step, Store.everywhere, sent, split_, ready, List.count_append, List.count_nil]
    simp only [ids, List.map_nil, List.count_nil]
    omega

theorem sent_cons (step : Step) (rest : List Step) (id : Nat) :
    (sent (step :: rest)).count id = (sent [step]).count id + (sent rest).count id := by
  cases step <;> simp [sent, List.count_cons]
  omega

theorem run_moves (steps : List Step) (store : Store) (id : Nat) :
    (store.run steps).everywhere.count id = store.everywhere.count id + (sent steps).count id := by
  induction steps generalizing store with
  | nil => simp [Store.run, sent]
  | cons step rest ih =>
    have := ih (store.step step)
    have moved := step_moves store step id
    have := sent_cons step rest id
    simp only [Store.run, List.foldl_cons] at *
    omega

/-- Each message that was sent is in one place, and only there. -/
theorem one_place (steps : List Step) (new : (sent steps).Nodup) (id : Nat) (was : id ∈ sent steps) :
    ((Store.run {} steps).everywhere).count id = 1 := by
  rw [run_moves]
  simp [Store.everywhere, ids, new.count, was]

/-- No message is lost: it waits, it runs, it is a dead letter for the user to look at, it was
delivered, or the user discarded it. -/
theorem never_lost (steps : List Step) (new : (sent steps).Nodup) (id : Nat) (was : id ∈ sent steps) :
    let store := Store.run {} steps
    id ∈ ids store.waiting ∨ id ∈ ids store.inFlight ∨ id ∈ ids store.dead
      ∨ id ∈ store.delivered ∨ id ∈ store.discarded := by
  have one := one_place steps new id was
  have : id ∈ (Store.run {} steps).everywhere := List.count_pos_iff.mp (by omega)
  simpa [Store.everywhere, or_assoc] using this

/-- A message runs once at a time: no two consumers have it. -/
theorem runs_once_at_a_time (steps : List Step) (new : (sent steps).Nodup) :
    (ids (Store.run {} steps).inFlight).Nodup := by
  rw [List.nodup_iff_count]
  intro id
  have moved := run_moves steps {} id
  have atMost := List.nodup_iff_count.mp new id
  simp only [Store.everywhere, ids, List.count_append, List.map_nil, List.count_nil] at moved ⊢
  omega

/-! ## Delivered is delivered -/

theorem step_keeps_delivered (store : Store) (step : Step) (id : Nat) (was : id ∈ store.delivered) :
    id ∈ (store.step step).delivered := by
  cases step <;> simp only [Store.step] <;> (repeat' split) <;> simp [was]

theorem run_keeps_delivered (steps : List Step) (store : Store) (id : Nat)
    (was : id ∈ store.delivered) : id ∈ (store.run steps).delivered := by
  induction steps generalizing store with
  | nil => exact was
  | cons step rest ih => exact ih _ (step_keeps_delivered store step id was)

theorem run_append (before after : List Step) (store : Store) :
    store.run (before ++ after) = (store.run before).run after := by
  simp [Store.run]

/-- A message that a worker said it is done with is never handed out again, whatever comes after:
it does not wait, it does not run, and nobody can put it back. -/
theorem delivered_once (before after : List Step) (new : (sent (before ++ after)).Nodup) (id : Nat)
    (was : id ∈ (Store.run {} before).delivered) :
    let store := Store.run {} (before ++ after)
    id ∉ ids store.waiting ∧ id ∉ ids store.inFlight ∧ id ∉ ids store.dead := by
  have still : id ∈ (Store.run {} (before ++ after)).delivered := by
    rw [run_append]
    exact run_keeps_delivered after _ id was
  have moved := run_moves (before ++ after) {} id
  have atMost := List.nodup_iff_count.mp new id
  have one : 1 ≤ (Store.run {} (before ++ after)).delivered.count id := List.count_pos_iff.mpr still
  simp only [Store.everywhere, ids, List.count_append, List.map_nil, List.count_nil] at moved
  refine ⟨?_, ?_, ?_⟩ <;>
    (intro isIn
     have := List.count_pos_iff.mpr isIn
     simp only [ids] at this
     omega)

/-! ## Retries end, and a message is only ever late -/

/-- A queue with `retries` tries never holds a message that failed as often. -/
def Bounded (retries : Nat) (store : Store) : Prop :=
  ∀ job, job ∈ store.waiting ∨ job ∈ store.inFlight → job.attempts < retries

def Keeps (retries : Nat) : Step → Prop
  | .nack _ most _ _ => most = retries
  | _ => True

theorem take_mem {is : Job → Bool} {jobs rest : List Job} {job : Job}
    (found : take is jobs = some (job, rest)) : job ∈ jobs ∧ ∀ one ∈ rest, one ∈ jobs := by
  induction jobs generalizing job rest with
  | nil => simp [take] at found
  | cons first others ih =>
    simp only [take] at found
    split at found
    · simp only [Option.some.injEq, Prod.mk.injEq] at found
      obtain ⟨rfl, rfl⟩ := found
      exact ⟨by simp, fun one isIn => by simp [isIn]⟩
    · simp only [Option.map_eq_some_iff, Prod.mk.injEq, Prod.exists] at found
      obtain ⟨one, left, isIt, rfl, rfl⟩ := found
      obtain ⟨isIn, others_⟩ := ih isIt
      refine ⟨by simp [isIn], fun other there => ?_⟩
      simp only [List.mem_cons] at there ⊢
      exact there.imp id (others_ other)

theorem step_bounded (retries : Nat) (some_ : 0 < retries) (store : Store) (step : Step)
    (same : Keeps retries step) (bounded : Bounded retries store) :
    Bounded retries (store.step step) := by
  intro job isIn
  cases step with
  | enqueue id now =>
    simp only [Store.step, List.mem_append, List.mem_singleton] at isIn
    rcases isIn with (a | rfl) | b
    · exact bounded job (.inl a)
    · exact some_
    · exact bounded job (.inr b)
  | dequeue now =>
    simp only [Store.step] at isIn
    split at isIn
    · rename_i taken rest found
      obtain ⟨was, others⟩ := take_mem found
      simp only [List.mem_append, List.mem_singleton] at isIn
      rcases isIn with a | b | rfl
      · exact bounded job (.inl (others job a))
      · exact bounded job (.inr b)
      · exact bounded job (.inl was)
    · exact bounded job isIn
  | ack id =>
    simp only [Store.step] at isIn
    split at isIn
    · rename_i taken rest found
      rcases isIn with a | b
      · exact bounded job (.inl a)
      · exact bounded job (.inr ((take_mem found).2 job b))
    · exact bounded job isIn
  | nack id most first now =>
    simp only [Keeps] at same
    simp only [Store.step] at isIn
    split at isIn
    · rename_i taken rest found
      split at isIn
      · rename_i less
        simp only [List.mem_append, List.mem_singleton] at isIn
        rcases isIn with (a | rfl) | b
        · exact bounded job (.inl a)
        · simpa [same] using less
        · exact bounded job (.inr ((take_mem found).2 job b))
      · rcases isIn with a | b
        · exact bounded job (.inl a)
        · exact bounded job (.inr ((take_mem found).2 job b))
    · exact bounded job isIn
  | requeue id now =>
    simp only [Store.step] at isIn
    split at isIn
    · rename_i taken rest found
      obtain ⟨was, others⟩ := take_mem found
      simp only [List.mem_cons] at isIn
      rcases isIn with (rfl | a) | b
      · exact bounded taken (.inr was)
      · exact bounded job (.inl a)
      · exact bounded job (.inr (others job b))
    · exact bounded job isIn
  | redrive id now =>
    simp only [Store.step] at isIn
    split at isIn
    · simp only [List.mem_append, List.mem_singleton] at isIn
      rcases isIn with (a | rfl) | b
      · exact bounded job (.inl a)
      · exact some_
      · exact bounded job (.inr b)
    · exact bounded job isIn
  | discard id =>
    simp only [Store.step] at isIn
    split at isIn <;> exact bounded job isIn
  | restart now =>
    simp only [Store.step, List.mem_append, List.mem_map, List.not_mem_nil, or_false] at isIn
    rcases isIn with ⟨old, was, rfl⟩ | a
    · exact bounded old (.inr was)
    · exact bounded job (.inl a)

/-- No message is tried for ever: with `retries` tries, one that fails each time is a dead letter
after that many, and a restart doesn't give it more. -/
theorem retries_end (retries : Nat) (some_ : 0 < retries) (steps : List Step)
    (same : ∀ step ∈ steps, Keeps retries step) : Bounded retries (Store.run {} steps) := by
  have : ∀ store, Bounded retries store → Bounded retries (store.run steps) := by
    induction steps with
    | nil => exact fun _ bounded => bounded
    | cons step rest ih =>
      exact fun store bounded => ih (fun later isIn => same later (by simp [isIn])) _
        (step_bounded retries some_ store step (same step (by simp)) bounded)
  exact this {} (by simp [Bounded])

theorem a_failure_counts (store : Store) (id retries first now : Nat) (job : Job) (rest : List Job)
    (found : take (·.id == id) store.inFlight = some (job, rest)) :
    (job.attempts + 1 < retries →
      ⟨job.id, job.attempts + 1, now + backoff first (job.attempts + 1)⟩
        ∈ (store.step (.nack id retries first now)).waiting)
    ∧ (retries ≤ job.attempts + 1 →
      job.id ∈ ids (store.step (.nack id retries first now)).dead) := by
  simp only [Store.step, found]
  constructor
  · intro less
    simp [less]
  · intro most
    have : ¬ job.attempts + 1 < retries := by omega
    simp [this, ids]

/-- When the time of a message has come, the next consumer that asks gets one: none waits for
another that is not ready yet. -/
theorem never_stuck (store : Store) (job : Job) (now : Nat) (waits : job ∈ store.waiting)
    (ready : job.readyAt ≤ now) :
    ∃ next ∈ store.waiting, next.readyAt ≤ now ∧ next ∈ (store.step (.dequeue now)).inFlight := by
  have : ∃ next rest, take (·.readyAt ≤ now) store.waiting = some (next, rest) := by
    generalize store.waiting = jobs at waits
    induction jobs with
    | nil => cases waits
    | cons first others ih =>
      by_cases yes : first.readyAt ≤ now
      · exact ⟨first, others, by simp [take, yes]⟩
      · simp only [List.mem_cons] at waits
        rcases waits with rfl | later
        · exact absurd ready yes
        · obtain ⟨next, rest, found⟩ := ih later
          exact ⟨next, first :: rest, by simp [take, yes, found]⟩
  obtain ⟨next, rest, found⟩ := this
  refine ⟨next, (take_mem found).1, by simpa using (take_is found).1, ?_⟩
  simp [Store.step, found]

/-! ## What a restart finds

A step is written to a journal before it happens, with its number. From time to time the store
writes all it has in one file, and then removes the journals that this file covers. The worker can
be killed between any two of these, and a write can fail. -/

structure Snapshot where
  number : Nat
  store : Store

/-- Reads a journal on top of a snapshot: what the snapshot has already is passed over. -/
def Snapshot.read (snapshot : Snapshot) (journal : List (Nat × Step)) : Snapshot :=
  journal.foldl
    (fun have_ (number, step) =>
      if number > have_.number then ⟨number, have_.store.step step⟩ else have_)
    snapshot

structure Disk where
  snapshot : Snapshot
  journal : List (Nat × Step)

structure World where
  live : Snapshot := ⟨0, {}⟩
  disk : Disk := ⟨⟨0, {}⟩, []⟩
  /-- What the compaction that runs has to write. -/
  copy : Option Snapshot := none

inductive Event where
  /-- A step that reached the journal, and so happened. -/
  | commit (step : Step)
  /-- One that didn't: the caller is told, and what is left of the line is passed over. -/
  | failed
  /-- The compaction takes a copy, writes it over the old file in one go, and removes the journals up
  to a number that the file covers. -/
  | copy
  | write
  | remove (upTo : Nat)
  /-- The worker is killed and another one begins. -/
  | killed (now : Nat)

def World.event (world : World) : Event → World
  | .commit step =>
    let number := world.live.number + 1
    { world with
      live := ⟨number, world.live.store.step step⟩
      disk := { world.disk with journal := world.disk.journal ++ [(number, step)] } }
  | .failed => world
  | .copy => { world with copy := some world.live }
  | .write =>
    match world.copy with
    | some copy => { world with disk := { world.disk with snapshot := copy }, copy := none }
    | none => world
  | .remove upTo =>
    if upTo ≤ world.disk.snapshot.number then
      let journal := world.disk.journal.filter fun (number, _) => number > upTo
      { world with disk := { world.disk with journal } }
    else world
  | .killed now =>
    -- Only what is on the disk is left. The new worker writes what it begins with before it does
    -- anything else; killed before that, it changed nothing.
    let found := world.disk.snapshot.read world.disk.journal
    let begins : Snapshot := ⟨found.number, found.store.step (.restart now)⟩
    { live := begins, disk := { world.disk with snapshot := begins }, copy := none }

def World.run (world : World) (events : List Event) : World :=
  events.foldl World.event world

theorem read_append (snapshot : Snapshot) (journal more : List (Nat × Step)) :
    snapshot.read (journal ++ more) = (snapshot.read journal).read more := by
  simp [Snapshot.read]

theorem read_old (snapshot : Snapshot) (journal : List (Nat × Step))
    (old : ∀ line ∈ journal, line.1 ≤ snapshot.number) : snapshot.read journal = snapshot := by
  induction journal with
  | nil => rfl
  | cons line rest ih =>
    have no : ¬ line.1 > snapshot.number := by have := old line (by simp); omega
    have := ih (fun later isIn => old later (by simp [isIn]))
    simpa [Snapshot.read, no] using this

theorem read_grows (snapshot : Snapshot) (journal : List (Nat × Step)) :
    snapshot.number ≤ (snapshot.read journal).number := by
  induction journal generalizing snapshot with
  | nil => exact Nat.le_refl _
  | cons line rest ih =>
    simp only [Snapshot.read, List.foldl_cons]
    split
    · rename_i more
      exact Nat.le_trans (Nat.le_of_lt more) (ih ⟨line.1, _⟩)
    · exact ih snapshot

theorem read_without_old (snapshot : Snapshot) (journal : List (Nat × Step)) (upTo : Nat)
    (covered : upTo ≤ snapshot.number) :
    snapshot.read (journal.filter fun (number, _) => number > upTo) = snapshot.read journal := by
  induction journal generalizing snapshot with
  | nil => rfl
  | cons line rest ih =>
    by_cases keep : line.1 > upTo
    · have : decide (line.1 > upTo) = true := by simpa using keep
      simp only [List.filter_cons, this, if_true, Snapshot.read, List.foldl_cons]
      split
      · rename_i more
        exact ih ⟨line.1, _⟩ (by simp only; omega)
      · exact ih snapshot covered
    · have : decide (line.1 > upTo) = false := by simpa using keep
      have no : ¬ line.1 > snapshot.number := by omega
      have := ih snapshot covered
      simp only [List.filter_cons, *, Snapshot.read, List.foldl_cons] at this ⊢
      simpa [no] using this

structure World.Sound (world : World) : Prop where
  journal : ∀ line ∈ world.disk.journal, line.1 ≤ world.live.number
  disk : world.disk.snapshot.read world.disk.journal = world.live
  copy : ∀ copy, world.copy = some copy →
    copy.read world.disk.journal = world.live ∧ world.disk.snapshot.number ≤ copy.number

theorem event_is_sound (world : World) (event : Event) (sound : world.Sound) :
    (world.event event).Sound := by
  have one : ∀ step, Snapshot.read world.live [(world.live.number + 1, step)]
      = ⟨world.live.number + 1, world.live.store.step step⟩ := by
    intro step
    simp [Snapshot.read]
  cases event with
  | commit step =>
    refine ⟨?_, ?_, ?_⟩
    · intro line isIn
      simp only [World.event, List.mem_append, List.mem_singleton] at isIn ⊢
      rcases isIn with old | rfl
      · exact Nat.le_succ_of_le (sound.journal line old)
      · exact Nat.le_refl _
    · simp only [World.event, read_append, sound.disk, one]
    · intro copy is
      have := sound.copy copy is
      exact ⟨by simp only [World.event, read_append, this.1, one], this.2⟩
  | failed => exact sound
  | copy =>
    refine ⟨sound.journal, sound.disk, ?_⟩
    intro copy is
    simp only [World.event, Option.some.injEq] at is
    subst is
    refine ⟨read_old _ _ sound.journal, ?_⟩
    have := read_grows world.disk.snapshot world.disk.journal
    rw [sound.disk] at this
    exact this
  | write =>
    simp only [World.event]
    split
    · rename_i copy is
      exact ⟨sound.journal, (sound.copy copy is).1, by simp⟩
    · exact sound
  | remove upTo =>
    simp only [World.event]
    split
    · rename_i covered
      refine ⟨?_, ?_, ?_⟩
      · intro line isIn
        exact sound.journal line (List.mem_filter.mp isIn).1
      · simpa only [read_without_old _ _ _ covered] using sound.disk
      · intro copy is
        have := sound.copy copy is
        refine ⟨?_, this.2⟩
        simpa only [read_without_old _ _ _ (Nat.le_trans covered this.2)] using this.1
    · exact sound
  | killed now =>
    refine ⟨?_, ?_, by simp [World.event]⟩
    · intro line isIn
      simp only [World.event, sound.disk] at isIn ⊢
      exact sound.journal line isIn
    · simp only [World.event, sound.disk]
      exact read_old _ _ sound.journal

theorem always_sound (events : List Event) : (World.run {} events).Sound := by
  have : ∀ world : World, world.Sound → (world.run events).Sound := by
    induction events with
    | nil => exact fun _ sound => sound
    | cons event rest ih => exact fun world sound => ih _ (event_is_sound world event sound)
  exact this {} ⟨by simp, rfl, by simp⟩

/-- Killed at any moment, also in the middle of a compaction, the next worker finds exactly what the
last one had told its callers. -/
theorem a_restart_finds_everything (events : List Event) :
    let world := World.run {} events
    world.disk.snapshot.read world.disk.journal = world.live :=
  (always_sound events).disk

/-- The steps that happened. -/
def happened : List Event → List Step
  | [] => []
  | .commit step :: rest => step :: happened rest
  | .killed now :: rest => .restart now :: happened rest
  | _ :: rest => happened rest

theorem live_is_what_happened (events : List Event) (world : World) (sound : world.Sound) :
    (world.run events).live.store = world.live.store.run (happened events) := by
  induction events generalizing world with
  | nil => rfl
  | cons event rest ih =>
    have next := ih (world.event event) (event_is_sound world event sound)
    simp only [World.run, List.foldl_cons] at next ⊢
    rw [next]
    cases event with
    | commit step => rfl
    | killed now => simp [World.event, happened, Store.run, sound.disk]
    | failed => rfl
    | copy => rfl
    | write => simp only [World.event, happened]; split <;> rfl
    | remove upTo => simp only [World.event, happened]; split <;> rfl

/-- The promise: a message that the queue took, and said so, is never lost, and one that was
delivered is never delivered again, with every failed write and every killed worker between. -/
theorem the_promise (events : List Event) (new : (sent (happened events)).Nodup) (id : Nat)
    (was : id ∈ sent (happened events)) :
    let store := (World.run {} events).live.store
    store.everywhere.count id = 1 := by
  have := live_is_what_happened events {} ⟨by simp, rfl, by simp⟩
  simp only [this]
  exact one_place (happened events) new id was

end Queue
