import Entry
import Kept

/-!
# What the functions do

For each function a `Run`: what it asks for, in which order, and what it replies and tells. The code
of the function is that run (`Rust.lean`), so what holds of the run holds of the code.

`Truth` is the same for all that change an entry: the reply and the event say what the store did.
-/

open Iii Aeneas Aeneas.Std Result

namespace State

variable {d : Data} {A Answer : Type}

abbrev entry : Name := name! "state:Entry"
abbrev onChanged : Name := name! "state::on-changed"

/-! ## Functions that change one entry -/

section change
variable {V R Reply : Type} {k : Kinds}

/-- What a function makes of the answer to its step: the message for `state::on-changed`, if it
tells one, and its reply. -/
abbrev Says (k : Kinds) (Reply : Type) := k.Result → k.Stamp → Option k.Message × Reply

/-- What it does with the answer of the store. -/
def announce (tell : Says k Reply) :
    Option (k.Result × k.Stamp) → Run (asks k) (Refusable Reply)
  | none => .done (.Err (.Store ()))
  | some (seen, stamp) => match tell seen stamp with
    | (none, reply) => .done (.Ok reply)
    | (some message, reply) => .ask (.call onChanged message) fun _ => .done (.Ok reply)

/-- One step of one entry, and then what it says of it. `refused`: why it does not even ask. -/
def changing (refused : Option (state_decide.Refused Unit)) (place : k.Place)
    (step : Option k.Value → k.Result × Option k.Value) (tell : Says k Reply) :
    Run (asks k) (Refusable Reply) :=
  match refused with
  | some why => .done (.Err why)
  | none => .ask (.update entry place step) (announce tell)

theorem within_announce {tell : Says k Reply} {allowed : List Effect}
    (call : Effect.call onChanged ∈ allowed) (answer) : Within allowed (announce tell answer) := by
  unfold announce
  split
  · exact .done _
  · split
    · exact .done _
    · refine .ask ?_ fun _ => .done _
      intro effect touched
      cases touched with
      | head => exact call
      | tail _ none => cases none

theorem within_changing (refused) (place : k.Place) (step) (tell : Says k Reply) :
    Within [.read entry, .write entry, .call onChanged] (changing refused place step tell) := by
  unfold changing
  split
  · exact .done _
  · refine .ask ?_ (within_announce (.tail _ (.tail _ (.head _))))
    intro effect touched
    cases touched with
    | head => exact .head _
    | tail _ touched => cases touched with
      | head => exact .tail _ (.head _)
      | tail _ none => cases none

/-- After the change, nothing that a function does changes an entry. -/
theorem announce_keeps {fails : Fails} {tell : Says k Reply} {answer} {middle after : Store k} {asked}
    (real : Asked (world fails) (announce tell answer) middle asked after) :
    after.held = middle.held := by
  unfold announce at real
  split at real
  · cases real; rfl
  · split at real
    · cases real; rfl
    · cases real with
      | stop => rfl
      | ask answers rest => cases answers; cases rest; rfl

/-- The store after a message. -/
def Told (store : Store k) : Option k.Message → Store k
  | none => store
  | some message => { store with told := (onChanged, message) :: store.told }

theorem now_held (before : Store k) (place : k.Place) (value : k.Value) (message) :
    (Told (before.write entry place (some value)) message).held entry place = some value := by
  cases message <;> simp [Told, Store.write, Store.put]

/-- **The reply and the event say what the store did.** A call that gets a reply made its step of what
the entry held, that is what the entry holds now, and the reply and the one event, if there is one,
are of just that step. -/
theorem changing_truth {fails : Fails} {place : k.Place} {step} {tell : Says k Reply}
    {before after : Store k} {refused} {reply : Reply}
    (ends : Ends (world fails) (changing refused place step tell) before after (.Ok reply)) :
    refused = none ∧ ∃ stamp, (tell (step (before.held entry place)).1 stamp).2 = reply ∧
      after = Told (before.write entry place (step (before.held entry place)).2)
        (tell (step (before.held entry place)).1 stamp).1 := by
  cases refused with
  | some why => cases ends
  | none =>
    refine ⟨rfl, ?_⟩
    cases ends with
    | ask answers rest =>
      cases answers with
      | away | lost => cases rest
      | update stamp =>
        refine ⟨stamp, ?_⟩
        revert rest
        simp only [announce]
        rcases tell (step (before.held entry place)).1 stamp with ⟨_ | message, said⟩
        · intro rest; cases rest; exact ⟨rfl, rfl⟩
        · intro rest
          cases rest with
          | ask heard rest => cases heard; cases rest; exact ⟨rfl, rfl⟩

/-- With a store that answers, every call that is not refused comes to such an end. -/
theorem changing_ends (place : k.Place) (step) (tell : Says k Reply) (before : Store k)
    (stamp : k.Stamp) (heard : k.Heard) :
    Ends (world steady) (changing none place step tell) before
      (Told (before.write entry place (step (before.held entry place)).2)
        (tell (step (before.held entry place)).1 stamp).1)
      (.Ok (tell (step (before.held entry place)).1 stamp).2) := by
  refine .ask (.update stamp) ?_
  simp only [announce]
  rcases tell (step (before.held entry place)).1 stamp with ⟨_ | message, said⟩
  · exact .done _ _
  · exact .ask (.call heard) (.done _ _)

/-- **Safe to try again**, when the step of what the step left is the step again: whatever failed, and
wherever the earlier tries stopped, the entries are as after no call or as after exactly one. -/
theorem changing_retry {place : k.Place} {step} {tell : Says k Reply} {refused}
    (stamp : k.Stamp) (heard : k.Heard)
    (again : ∀ held value, (step held).2 = some value →
      (step (some value)).2 = none ∨ (step (some value)).2 = some value) :
    Law.retry.Holds (changing refused place step tell) := by
  intro fails s after tried
  cases refused with
  | some why =>
    left
    induction tried with
    | never => rfl
    | again _ real ih => cases real; exact ih
  | none =>
    -- The entries are as at the start, or as after the one change.
    let one := s.write entry place (step (s.held entry place)).2
    have next : ∀ middle : Store k, middle.held = s.held ∨ middle.held = one.held →
        (middle.write entry place (step (middle.held entry place)).2).held = one.held := by
      intro middle was
      rcases was with same | same
      · cases new : (step (s.held entry place)).2 <;> simp [one, same, new, Store.write, Store.put]
      · cases new : (step (s.held entry place)).2 with
        | none => simp [one, new, Store.write] at same; simp [one, same, new, Store.write]
        | some value =>
          have now : middle.held entry place = some value := by
            rw [same]; simp [one, new, Store.write, Store.put]
          rw [now]
          rcases again _ _ new with nothing | equal
          · rw [nothing]; exact same
          · rw [equal]
            have : one = s.put entry place (some value) := by simp [one, new, Store.write]
            rw [this] at same ⊢
            exact Store.put_again (.inr same)
    have either : after.held = s.held ∨ after.held = one.held := by
      induction tried with
      | never => exact .inl rfl
      | again _ real ih =>
        cases real with
        | stop => exact ih
        | ask answers rest =>
          rw [announce_keeps rest]
          cases answers with
          | update => exact .inr (next _ ih)
          | away => exact ih
          | lost => exact .inr (next _ ih)
    rcases either with same | same
    · exact .inl same
    · refine .inr ⟨_, _, changing_ends place step tell s stamp heard, same.trans ?_⟩
      cases (tell (step (s.held entry place)).1 stamp).1 <;> rfl

end change

/-! ## The events -/

/-- What `state::on-changed` is told of an entry that has a value now. -/
def stored (old : Option d.Value) (new : d.Value) (order : Option U64) : state_decide.Event d.Value :=
  ⟨if old.isNone then .Created else .Updated, old, some new, order⟩

/-! ## The steps, and what is said of them -/

section
variable (place : d.Name × d.Name)

/-- `state::set`. -/
def setting (request : SetRequest d) :
    Run (asks (d.kinds (state_decide.kept.Done d.Value Unit)))
      (Refusable (state_decide.Changed d.Value Unit)) :=
  changing
    (if request.reserved request.place.1 then some .Reserved
      else if request.too_large then some .TooLarge else none)
    request.place (fun was => did was (.Put request.value, ()))
    fun done order => (some (request.place, stored done.old request.value (placed (done, order)).order),
      ⟨done.old, request.value, ()⟩)

/-- `state::update`. -/
def updating {e : Edits} (request : UpdateRequest e) :
    Run (asks (e.data.kinds (state_decide.kept.Done e.data.Value (e.data.Value × e.Notes))))
      (Refusable (state_decide.Changed e.data.Value e.Notes)) :=
  changing (if request.reserved request.place.1 then some .Reserved else none)
    request.place (fun was => did was (.Put (e.apply request.edit was).1, e.apply request.edit was))
    fun done order => (some (request.place, stored done.old done.seen.1 (placed (done, order)).order),
      ⟨done.old, done.seen.1, done.seen.2⟩)

/-- Whether `held` may be replaced. -/
def allows (swap : state_decide.Swap d.Value) (held : Option d.Value) : Bool :=
  if swap.create then held.isNone
  else match swap.expected, held with
    | none, none => true
    | none, some got => d.is_null got
    | some want, none => d.is_null want
    | some want, some got => (d.is_null want && d.is_null got) || d.same want got

/-- One step of the store: read, decide and write. -/
def swapping (swap : state_decide.Swap d.Value) (held : Option d.Value) :
    state_decide.kept.Done d.Value (Option d.Value) × Option d.Value :=
  did held (if allows swap held then (.Put swap.value, none) else (.Keep, held))

/-- `state::compare-and-set`. -/
def comparing (request : SwapRequest d) :
    Run (asks (d.kinds (state_decide.kept.Done d.Value (Option d.Value))))
      (Refusable (state_decide.Swapped d.Value)) :=
  changing
    (if request.reserved request.place.1 then some .Reserved
      else if request.swap.create && request.swap.expected.isSome then some .CreateWithExpected
      else none)
    request.place (swapping request.swap)
    fun done order =>
      if done.stepped then
        (some (request.place, stored done.old request.swap.value order), ⟨true, none⟩)
      else (none, ⟨false, some (done.seen.getD d.null)⟩)

/-- `state::delete`. -/
def deleting (request : OneRequest d) :
    Run (asks (d.kinds Unit)) (Refusable (Option d.Value)) :=
  if request.reserved request.place.1 then .done (.Err .Reserved)
  else .ask (.read entry request.place) fun
    | none => .done (.Err (.Unread ()))
    | some _ => .ask (.delete entry request.place) fun
      | none => .done (.Err (.Store ()))
      | some (old, order) =>
        .ask (.call onChanged (request.place, ⟨.Deleted, old, none, order⟩)) fun _ => .done (.Ok old)

end

/-! ## Functions with one question -/

/-- The Rust `ask`: the reply is what `say` makes of the answer. -/
def once {k : Kinds} (question : Ask k) (read : (asks k).Answer question → Option Answer)
    (reserved : Bool) : Run (asks k) (Refusable Answer) :=
  if reserved then .done (.Err .Reserved)
  else .ask question fun answer => match read answer with
    | some answer => .done (.Ok answer)
    | none => .done (.Err (.Store ()))

theorem within_once {k : Kinds} {question : Ask k} {read : (asks k).Answer question → Option Answer}
    {reserved : Bool} {allowed : List Effect}
    (here : ∀ effect ∈ question.touches, effect ∈ allowed) :
    Within allowed (once question read reserved) := by
  unfold once
  split
  · exact .done _
  · refine .ask here fun answer => ?_
    split <;> exact .done _

theorem within_deleting (request : OneRequest d) :
    Within [.read entry, .delete entry, .call onChanged] (deleting request) := by
  unfold deleting
  split
  · exact .done _
  refine .ask ?_ fun answer => ?_
  · intro effect touched
    cases touched with
    | head => exact .head _
    | tail _ none => cases none
  · split
    · exact .done _
    · refine .ask ?_ fun answer => ?_
      · intro effect touched
        cases touched with
        | head => exact .head _
        | tail _ touched => cases touched with
          | head => exact .tail _ (.head _)
          | tail _ none => cases none
      · split
        · exact .done _
        · refine .ask ?_ fun _ => .done _
          intro effect touched
          cases touched with
          | head => exact .tail _ (.tail _ (.head _))
          | tail _ none => cases none

/-- `state::delete` leaves nothing, whatever was there. -/
theorem deleting_retry (request : OneRequest d) : Law.retry.Holds (deleting request) := by
  intro fails s after tried
  cases reserved : request.reserved request.place.1 with
  | true =>
    have run : deleting request = .done (.Err .Reserved) := by simp [deleting, reserved]
    left
    induction tried with
    | never => rfl
    | again _ real ih => rw [run] at real; cases real; exact ih
  | false =>
    have either : after.held = s.held ∨ after.held = (s.put entry request.place none).held := by
      induction tried with
      | never => exact .inl rfl
      | again _ real ih =>
        simp only [deleting, reserved, Bool.false_eq_true, ite_false] at real
        cases real with
        | stop => exact ih
        | ask looked rest =>
          cases looked with
          | unread => cases rest; exact ih
          | read =>
            cases rest with
            | stop => exact ih
            | ask answers rest =>
              cases answers with
              | undeleted => cases rest; exact ih
              | deletedUnheard => cases rest; exact .inr (Store.put_again ih)
              | delete =>
                cases rest with
                | stop => exact .inr (Store.put_again ih)
                | ask answers rest => cases answers; cases rest; exact .inr (Store.put_again ih)
    rcases either with same | same
    · exact .inl same
    · have ends : ∃ one reply, Ends (world steady) (deleting request) s one reply ∧
          one.held = (s.put entry request.place none).held := by
        simp only [deleting, reserved, Bool.false_eq_true, ite_false]
        exact ⟨_, _, .ask .read (.ask (.delete none) (.ask (.call ()) (.done _ _))), rfl⟩
      obtain ⟨_, _, ends, held⟩ := ends
      exact .inr ⟨_, _, ends, same.trans held.symm⟩

/-! ## What a caller, and who observes, can count on -/

/-- `state::set`: the entry has the value now, `old` is what it held, and one event says the same. -/
theorem set_truth {fails : Fails} {request : SetRequest d} {before after}
    {reply : state_decide.Changed d.Value Unit}
    (ends : Ends (world fails) (setting request) before after (.Ok reply)) :
    reply = ⟨before.held entry request.place, request.value, ()⟩ ∧
    after.held entry request.place = some request.value ∧
    ∃ order, after.told = (onChanged, request.place,
      stored (before.held entry request.place) request.value order) :: before.told := by
  obtain ⟨-, order, rfl, rfl⟩ := changing_truth ends
  exact ⟨rfl, now_held _ _ _ _, order, rfl⟩

/-- `state::update`: the entry holds what the operations make of what it held, `old` and `new` are the
two, and one event says the same. -/
theorem update_truth {fails : Fails} {e : Edits} {request : UpdateRequest e} {before after}
    {reply : state_decide.Changed e.data.Value e.Notes}
    (ends : Ends (world fails) (updating request) before after (.Ok reply)) :
    let was := before.held entry request.place
    let new := e.apply request.edit was
    reply = ⟨was, new.1, new.2⟩ ∧ after.held entry request.place = some new.1 ∧
    ∃ order, after.told = (onChanged, request.place, stored was new.1 order) :: before.told := by
  obtain ⟨-, order, rfl, rfl⟩ := changing_truth ends
  exact ⟨rfl, now_held _ _ _ _, order, rfl⟩

/-- `state::compare-and-set`: it says `swapped` exactly when the entry held what was expected. Then the
entry has the value now, and one event says so. Else nothing changed, nobody is told, and `current`
is what the entry holds. -/
theorem compare_and_set_truth {fails : Fails} {request : SwapRequest d} {before after}
    {reply : state_decide.Swapped d.Value}
    (ends : Ends (world fails) (comparing request) before after (.Ok reply)) :
    let was := before.held entry request.place
    if allows request.swap was then
      reply = ⟨true, none⟩ ∧ after.held entry request.place = some request.swap.value ∧
      ∃ order, after.told =
        (onChanged, request.place, stored was request.swap.value order) :: before.told
    else reply = ⟨false, some (was.getD d.null)⟩ ∧ after = before := by
  obtain ⟨-, order, rfl, rfl⟩ := changing_truth ends
  cases allowed : allows request.swap (before.held entry request.place) with
  | true =>
    simp only [allowed, swapping, did, ite_true]
    exact ⟨trivial, now_held _ _ _ _, order, rfl⟩
  | false => simp [allowed, swapping, did, Told, Store.write]

/-- `state::delete`: the entry is gone, the reply is what it held, and one event says the same. -/
theorem delete_truth {fails : Fails} {request : OneRequest d} {before after} {reply : Option d.Value}
    (ends : Ends (world fails) (deleting request) before after (.Ok reply)) :
    reply = before.held entry request.place ∧ after.held entry request.place = none ∧
    ∃ order, after.told = (onChanged, request.place,
      ⟨.Deleted, before.held entry request.place, none, order⟩) :: before.told := by
  unfold deleting at ends
  split at ends
  · cases ends
  cases ends with
  | ask looked rest => cases looked with
    | unread => cases rest
    | read => cases rest with
      | ask answers rest => cases answers with
        | undeleted | deletedUnheard => cases rest
        | delete order => cases rest with
          | ask heard rest =>
            cases heard; cases rest
            exact ⟨rfl, by simp [Store.put], order, rfl⟩

/-- `state::get`: the reply is what the entry holds. -/
theorem get_truth {fails : Fails} {place : d.Name × d.Name} {reserved} {before after}
    {reply : Option d.Value}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.read entry place) id reserved)
      before after (.Ok reply)) : reply = before.held entry place ∧ after = before := by
  unfold once at ends
  split at ends
  · cases ends
  cases ends with
  | ask answers rest => cases answers with
    | unread => cases rest
    | read => cases rest; exact ⟨rfl, rfl⟩

/-- A function that asks one question of many entries: the reply is made of what the store found. -/
theorem scan_truth {fails : Fails} {query : Data.Query d} {say : query.Found → Answer} {reserved}
    {before after} {reply : Answer}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry query) (Option.map say) reserved)
      before after (.Ok reply)) :
    after = before ∧ ∃ found, query.Finds (before.held entry) found ∧ reply = say found := by
  unfold once at ends
  split at ends
  · cases ends
  cases ends with
  | ask answers rest => cases answers with
    | unscanned => cases rest
    | scan finds => cases rest; exact ⟨rfl, _, finds, rfl⟩

end State
