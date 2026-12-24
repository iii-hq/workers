import Swap

/-!
# The Rust that runs is what the theorems are about

`*_is`: the code of a function is its run of `Functions.lean`, whatever it is answered, and it never
panics. `*_proven`: the whole claim of a registration, in the words of the engine.
-/

open Iii Aeneas Aeneas.Std Result

namespace State

variable {d : Data} {Answer : Type}

/-! ## The steps -/

theorem change_is {S V A : Type} (rust : state_decide.kept.Step S V A) (step : S)
    (does : Option V → state_decide.kept.Next V × A)
    (is : ∀ was, rust.next step was = ok (does was)) (stays : ∀ was, (does was).1 ≠ .Take) :
    change rust step = some fun was => did was (does was) := by
  have ends : ∀ was, ∃ after, rust.next step was = ok after ∧ after.1 ≠ .Take :=
    fun was => ⟨_, is was, stays was⟩
  unfold change
  rw [dite_eq_left_of_eq_true (eq_true ends)]
  congr 1
  funext was
  exact congrArg (did was) (Result.ok_injective ((ends was).choose_spec.1.symm.trans (is was)))

/-- `Swap::allows` is `allows`, and does not panic. -/
theorem allows_is (swap : state_decide.Swap d.Value) (held : Option d.Value) :
    state_decide.Swap.allows d.held swap held = ok (allows swap held) := by
  obtain ⟨expected, value, create⟩ := swap
  cases create <;> cases expected <;> cases held <;>
    simp [state_decide.Swap.allows, allows, Data.held, core.option.Option.is_none]
  rename_i want got
  cases d.is_null want <;> cases d.is_null got <;> simp

theorem swap_is (swap : state_decide.Swap d.Value) (held : Option d.Value) :
    (state_decide.Shared0Swap.Insts.State_decideKeptStepVOption d.held d.clone).next swap held =
      ok (if allows swap held then (.Put swap.value, none) else (.Keep, held)) := by
  simp only [state_decide.Shared0Swap.Insts.State_decideKeptStepVOption.next, allows_is, bind_ok]
  cases allows swap held <;> cases held <;> simp [Data.clone]

/-! ## The functions that change one entry -/

/-- The Rust `stored`. -/
theorem stored_is (old : Option d.Value) (new : d.Value) (order : Option U64) :
    state_decide.stored old new order = ok (stored old new order) := by
  cases old <;> rfl

theorem set_is (request : SetRequest d) : (set.code d request).Is (setting request) := by
  intro Memory provider memory
  change Provider (asks (d.kinds (state_decide.kept.Done d.Value Unit))) Memory at provider
  obtain ⟨place, reserved, too_large, value⟩ := request
  have steps := change_is (state_decide.Put.Insts.State_decideKeptStepVTuple d.Value) ⟨value⟩
    (fun _ => (.Put value, ())) (fun _ => rfl) (by simp)
  simp only [set, setting, changing]
  cases reserved place.1 with
  | true => simp [state_decide.set, ended, Run.with]
  | false => cases too_large with
    | true => simp [state_decide.set, ended, Run.with]
    | false =>
      rcases answer : provider (.update entry place fun was => did was (.Put value, ())) memory
        with ⟨_ | ⟨done, order⟩, after⟩ <;>
        simp [state_decide.set, changes, steps, answer, heard, ended, Run.with, announce, Data.clone,
          stored_is, placed]

theorem edited_is {e : Edits} (edit : e.Edit) (held : Option e.data.Value) :
    (state_decide.Edited.Insts.State_decideKeptStepVPair e.data.clone e.edit).next ⟨edit⟩ held =
      ok (.Put (e.apply edit held).1, e.apply edit held) := by
  simp [state_decide.Edited.Insts.State_decideKeptStepVPair.next, Edits.edit, Data.clone]
  rfl

theorem update_with {e : Edits} (place) (reserved : Bool) (edit : e.Edit) {Memory : Type}
    (provider : Provider (asks (e.data.kinds
      (state_decide.kept.Done e.data.Value (e.data.Value × e.Notes)))) Memory) (memory : Memory) :
    ended (state_decide.update e.data.clone e.edit
        (changes (state_decide.Edited.Insts.State_decideKeptStepVPair e.data.clone e.edit)
          place provider) memory reserved edit) =
      some ((changing (if reserved then some .Reserved else none) place
        (fun was => did was (.Put (e.apply edit was).1, e.apply edit was))
        (fun (done : state_decide.kept.Done e.data.Value (e.data.Value × e.Notes)) order =>
          (some (place, stored done.old done.seen.1 (placed (done, order)).order),
          (⟨done.old, done.seen.1, done.seen.2⟩ : state_decide.Changed e.data.Value e.Notes)))).with
        provider memory) := by
  have steps := change_is (state_decide.Edited.Insts.State_decideKeptStepVPair e.data.clone e.edit)
    ⟨edit⟩ _ (edited_is edit) (by simp)
  cases reserved with
  | true => simp [changing, state_decide.update, ended, Run.with]
  | false =>
    rcases answer : provider (.update entry place fun was =>
        did was (.Put (e.apply edit was).1, e.apply edit was)) memory
      with ⟨_ | ⟨⟨old, ⟨new, notes⟩, _, _, _⟩, order⟩, after⟩ <;>
      simp [changing, state_decide.update, changes, steps, answer, heard, ended, Run.with, announce,
        stored_is, placed]

theorem update_is {e : Edits} (request : UpdateRequest e) :
    (update.code e request).Is (updating request) := fun _ provider memory =>
  update_with request.place (request.reserved request.place.1) request.edit provider memory

theorem null_is : d.held.null = ok d.null := rfl

theorem compare_and_set_is (request : SwapRequest d) :
    (compare_and_set.code d request).Is (comparing request) := by
  intro Memory provider memory
  change Provider (asks (d.kinds (state_decide.kept.Done d.Value (Option d.Value)))) Memory at provider
  obtain ⟨place, reserved, swap⟩ := request
  have steps := change_is (state_decide.Shared0Swap.Insts.State_decideKeptStepVOption d.held d.clone)
    swap _ (swap_is swap) (fun was => by split <;> simp)
  have step : (fun was => did was (if allows swap was then (.Put swap.value, none) else (.Keep, was)))
    = swapping swap := rfl
  rw [step] at steps
  simp only [compare_and_set, comparing, changing]
  cases reserved place.1 with
  | true => simp [state_decide.compare_and_set, ended, Run.with]
  | false =>
    obtain ⟨expected, value, create⟩ := swap
    rcases answer : provider (.update entry place (swapping ⟨expected, value, create⟩)) memory
      with ⟨_ | ⟨⟨old, _ | seen, _ | _, _, _⟩, order⟩, after⟩ <;>
      cases create <;> cases expected <;>
      simp [state_decide.compare_and_set, changes, steps, answer, heard, ended, Run.with, announce,
        stored_is, placed, core.option.Option.is_some, null_is]

theorem delete_is (request : OneRequest d) : (delete.code d request).Is (deleting request) := by
  intro Memory provider memory
  change Provider (asks (d.kinds Unit)) Memory at provider
  obtain ⟨place, reserved⟩ := request
  simp only [delete, deleting]
  cases reserved place.1 with
  | true => simp [state_decide.delete, ended, Run.with]
  | false =>
    rcases looked : provider (.read entry place) memory with ⟨_ | _, after⟩
    · simp [state_decide.delete, looked, heard, ended, Run.with]
    · rcases answer : provider (.delete entry place) after with ⟨_ | ⟨_ | _, order⟩, last⟩ <;>
        simp [state_decide.delete, looked, answer, heard, ended, Run.with]

/-! ## The functions with one question -/

theorem ask_is {k : Kinds} (question : Ask k) (read : (asks k).Answer question → Option Answer)
    (reserved : Bool) {Memory : Type} (provider : Provider (asks k) Memory) (memory : Memory) :
    ended (state_decide.ask
        { ask := fun memory => heard (read (provider question memory).1, (provider question memory).2) }
        memory reserved) =
      some ((once question read reserved).with provider memory) := by
  cases reserved
  · rcases asked : provider question memory with ⟨answer, after⟩
    simp only [state_decide.ask, once, Run.with, asked, Bool.false_eq_true, ite_false]
    rcases said : read answer with _ | _ <;> simp [heard, ended, Run.with]
  · simp [state_decide.ask, once, Run.with, ended]

/-- What `listed` gives: `listed_is` says all of it. -/
noncomputable def shown {T : Type} (d : Data) (private_ : state_decide.names.Private (Reserved d) T)
    {O : Type} (order : state_decide.names.Order O T) (o : O) (reserved : Reserved d)
    (all : List T) : List T :=
  (ended (state_decide.names.listed (stack T) private_ order all reserved o)).getD all

section lists
variable {T O : Type} {private_ : state_decide.names.Private (Reserved d) T}
  {order : state_decide.names.Order O T} {o : O} {reserved : Reserved d} {hidden : T → Bool}
  {before : T → T → Bool} (links : ∀ p q r, before p q = true → before q r = true → before p r = true)
  (is : ∀ p q, order.before o p q = ok (before p q))
  (hides : ∀ one, private_.is_reserved reserved one = ok (hidden one))

include links is hides in
/-- All that are not reserved, each as often as the store said it, and in order. -/
theorem shown_is (all : List T) :
    state_decide.names.listed (stack T) private_ order all reserved o =
        ok (shown d private_ order o reserved all) ∧
      (shown d private_ order o reserved all).Perm (all.filter fun one => !hidden one) ∧
      (Distinct before all → (shown d private_ order o reserved all).Pairwise
        fun p q => before p q = true) := by
  obtain ⟨out, ends, same, sorted⟩ := listed_is links order o is private_ reserved hidden hides all
  have : shown d private_ order o reserved all = out := by simp [shown, ends, ended_ok]
  rw [this]; exact ⟨ends, same, sorted⟩

include links is hides in
/-- The Rust `list`. -/
theorem list_is {k : Kinds} (question : Ask k)
    (read : (asks k).Answer question → Option (List T))
    {Memory : Type} (provider : Provider (asks k) Memory) (memory : Memory) :
    state_decide.list (stack T)
        { ask := fun memory => heard (read (provider question memory).1, (provider question memory).2) }
        private_ order memory reserved o =
      ok ((once question (fun answer => (read answer).map (shown d private_ order o reserved)) false).with
        provider memory) := by
  rcases asked : provider question memory with ⟨answer, after⟩
  simp only [state_decide.list, once, Run.with, asked, Bool.false_eq_true, ite_false]
  rcases said : read answer with _ | all
  · simp [heard, Run.with]
  · simp [heard, Run.with, (shown_is links is hides all).1]

include links is hides in
/-- The Rust `list_first`. -/
theorem list_first_is {k : Kinds} (question : Ask k)
    (read : (asks k).Answer question → Option (List T)) (most : Usize)
    {Memory : Type} (provider : Provider (asks k) Memory) (memory : Memory) :
    ended (state_decide.list_first (stack T)
        { ask := fun memory => heard (read (provider question memory).1, (provider question memory).2) }
        private_ order memory reserved o most) =
      some ((once question (fun answer => (read answer).map fun all =>
        (shown d private_ order o reserved all).take most.val) false).with provider memory) := by
  have listed := list_is links is hides question read provider memory
  rcases asked : provider question memory with ⟨answer, after⟩
  simp only [once, Run.with, asked, Bool.false_eq_true, ite_false] at listed ⊢
  simp only [state_decide.list_first, listed]
  rcases said : read answer with _ | all
  · simp [Run.with, ended]
  · simp [Run.with, stack, ended]

end lists

/-! ## The orders -/

theorem scope_links (p q r : d.Name × Nat) (one : d.before p.1 q.1 = true)
    (two : d.before q.1 r.1 = true) : d.before p.1 r.1 = true := d.links _ _ _ one two

/-- The most keys first, and of as many, by name. -/
def most_first (d : Data) (a b : d.Name × Nat) : Bool :=
  if a.2 = b.2 then d.before a.1 b.1 else decide (b.2 < a.2)

theorem most_is (p q : d.Name × Nat) :
    (state_decide.names.Most.Insts.State_decideNamesOrder (count d) (by_scope d)).before ⟨()⟩ p q =
      ok (most_first d p q) := by
  simp only [state_decide.names.Most.Insts.State_decideNamesOrder.before, count, by_scope, bind_ok,
    most_first]
  by_cases same : p.2 = q.2
  · simp [same]
  · by_cases more : q.2 < p.2 <;> simp [same, more]

theorem most_links (p q r : d.Name × Nat) (one : most_first d p q = true)
    (two : most_first d q r = true) : most_first d p r = true := by
  simp only [most_first] at *
  by_cases a : p.2 = q.2 <;> by_cases b : q.2 = r.2
  · rw [ite_eq_left a] at one; rw [ite_eq_left b] at two
    rw [ite_eq_left (a.trans b)]; exact d.links _ _ _ one two
  · rw [a]; rw [ite_eq_right b] at two ⊢; exact two
  · rw [← b]; rw [ite_eq_right a] at one ⊢; exact one
  · rw [ite_eq_right a] at one; rw [ite_eq_right b] at two
    have less := Nat.lt_trans (of_decide_eq_true two) (of_decide_eq_true one)
    rw [ite_eq_right (Nat.ne_of_gt less)]; exact decide_eq_true less

/-! ## What the lists of scopes are -/

/-- The scopes that the caller may see. -/
noncomputable abbrev groups (d : Data) (reserved : Reserved d) (found : List d.Name) :=
  shown d (hides d) (by_name d) () reserved found
noncomputable abbrev counted (d : Data) (reserved : Reserved d) (found : List (d.Name × Nat)) :=
  shown d (hides_scope d) (by_scope d) () reserved found
noncomputable abbrev biggest (d : Data) (reserved : Reserved d) (found : List (d.Name × Nat)) :=
  shown d (hides_scope d) (state_decide.names.Most.Insts.State_decideNamesOrder (count d) (by_scope d))
    ⟨()⟩ reserved found

theorem groups_are (reserved : Reserved d) (found : List d.Name) :
    (groups d reserved found).Perm (found.filter fun scope => !reserved scope) ∧
      (Distinct d.before found → (groups d reserved found).Pairwise
        fun p q => d.before p q = true) :=
  (shown_is (before := d.before) (hidden := reserved) d.links (fun _ _ => rfl) (fun _ => rfl) found).2

theorem counted_are (reserved : Reserved d) (found : List (d.Name × Nat)) :
    (counted d reserved found).Perm (found.filter fun scope => !reserved scope.1) ∧
      (Distinct (fun p q => d.before p.1 q.1) found → (counted d reserved found).Pairwise
        fun p q => d.before p.1 q.1 = true) :=
  (shown_is (before := fun p q => d.before p.1 q.1) (hidden := fun scope => reserved scope.1)
    scope_links (fun _ _ => rfl) (fun _ => rfl) found).2

theorem biggest_are (reserved : Reserved d) (found : List (d.Name × Nat)) :
    (biggest d reserved found).Perm (found.filter fun scope => !reserved scope.1) ∧
      (Distinct (most_first d) found → (biggest d reserved found).Pairwise
        fun p q => most_first d p q = true) :=
  (shown_is (before := most_first d) (hidden := fun scope => reserved scope.1)
    most_links most_is (fun _ => rfl) found).2

/-- Two lists of the same ones, both in order, are one list. -/
theorem one_order {T : Type} {before : T → T → Bool} {a b : List T} (same : a.Perm b)
    (apart : ∀ p ∈ a, ∀ q ∈ a, before p q = true → before q p = true → p = q)
    (left : a.Pairwise fun p q => before p q = true) (right : b.Pairwise fun p q => before p q = true) :
    a = b :=
  List.Perm.eq_of_pairwise (fun p q here there one two => apart p here q (same.mem_iff.2 there) one two)
    left right same

theorem names_apart {names : List d.Name} (once : names.Nodup) : Distinct d.before names :=
  List.Pairwise.imp (fun other => d.apart _ _ other) once

theorem name_one (p q : d.Name) (one : d.before p q = true) (two : d.before q p = true) : p = q := by
  by_cases same : p = q
  · exact same
  · exact absurd (one.trans two.symm) (d.apart p q same)

theorem sizes_apart {sizes : List (d.Name × Nat)} (once : (sizes.map Prod.fst).Nodup) :
    Distinct (fun p q => d.before p.1 q.1) sizes ∧ Distinct (most_first d) sizes := by
  have other : sizes.Pairwise fun p q => p.1 ≠ q.1 := List.pairwise_map.1 once
  refine ⟨other.imp fun h => d.apart _ _ h, other.imp fun {p q} h => ?_⟩
  simp only [most_first]
  by_cases same : p.2 = q.2
  · rw [ite_eq_left same, ite_eq_left same.symm]; exact d.apart _ _ h
  · rw [ite_eq_right same, ite_eq_right (Ne.symm same)]
    intro both
    rcases Nat.lt_or_gt_of_ne same with less | more
    · exact Nat.lt_asymm less (of_decide_eq_true (both.trans (decide_eq_true less)))
    · exact Nat.lt_asymm more (of_decide_eq_true (both.symm.trans (decide_eq_true more)))

/-- `state::list_groups`: every scope that has an entry and that the caller may see, once, in the order
of their names, and no other. -/
theorem list_groups_truth {fails : Fails} {reserved : Reserved d} {before after}
    {reply : List d.Name}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry .names)
      (Option.map (groups d reserved)) false) before after (.Ok reply)) :
    after = before ∧ (reply.Pairwise fun p q => d.before p q = true) ∧ reply.Nodup ∧
    ∀ scope, scope ∈ reply ↔
      reserved scope = false ∧ ∃ key, before.held entry (scope, key) ≠ none := by
  obtain ⟨same, found, ⟨nodup, all⟩, rfl⟩ := scan_truth ends
  obtain ⟨perm, sorted⟩ := groups_are reserved found
  refine ⟨same, sorted (names_apart nodup), perm.nodup_iff.2 (nodup.filter _), fun scope => ?_⟩
  rw [perm.mem_iff, List.mem_filter, all]; simp [and_comm]

/-- What `state::scopes` and `state::scope-options` are made of: each scope that has an entry and that
the caller may see, once, with the number of its keys. -/
def Counts (reserved : Reserved d) (held : d.Name × d.Name → Option d.Value)
    (sizes : List (d.Name × Nat)) : Prop :=
  (sizes.map Prod.fst).Nodup ∧ ∀ scope size, (scope, size) ∈ sizes ↔ reserved scope = false ∧
    ∃ keys, Data.AllKeys held scope keys ∧ keys ≠ [] ∧ keys.length = size

theorem counts {reserved : Reserved d} {held : d.Name × d.Name → Option d.Value}
    {found : List (d.Name × Nat)} (finds : Data.Query.Finds .sizes held found)
    {list : List (d.Name × Nat)} (perm : list.Perm (found.filter fun one => !reserved one.1)) :
    Counts reserved held list := by
  refine ⟨((perm.map _).nodup_iff).2 (finds.1.sublist (List.filter_sublist.map _)), fun scope size => ?_⟩
  rw [perm.mem_iff, List.mem_filter, finds.2]; simp [and_comm]

/-- `state::scopes`: all of them, in the order of their names. -/
theorem scopes_truth {fails : Fails} {reserved : Reserved d} {before after}
    {reply : List (d.Name × Nat)}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry .sizes)
      (Option.map (counted d reserved)) false) before after (.Ok reply)) :
    after = before ∧ Counts reserved (before.held entry) reply ∧
    reply.Pairwise fun p q => d.before p.1 q.1 = true := by
  obtain ⟨same, found, finds, rfl⟩ := scan_truth ends
  obtain ⟨perm, sorted⟩ := counted_are reserved found
  exact ⟨same, counts finds perm, sorted (sizes_apart finds.1).1⟩

/-- `state::scope-options`: the first `most` of all of them, the one with the most keys first, and of as
many keys, by name. -/
theorem scope_options_truth {fails : Fails} {reserved : Reserved d} {most : Usize} {before after}
    {reply : List (d.Name × Nat)}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry .sizes)
      (Option.map fun found => (biggest d reserved found).take most.val) false)
      before after (.Ok reply)) :
    after = before ∧ ∃ all, Counts reserved (before.held entry) all ∧
      (all.Pairwise fun p q => most_first d p q = true) ∧ reply = all.take most.val := by
  obtain ⟨same, found, finds, rfl⟩ := scan_truth ends
  obtain ⟨perm, sorted⟩ := biggest_are reserved found
  exact ⟨same, _, counts finds perm, sorted (sizes_apart finds.1).2, rfl⟩

/-- `state::list`: the value of each key of the scope, once. -/
theorem list_truth {fails : Fails} {scope : d.Name} {reserved} {before after}
    {reply : List d.Value}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry (.values scope)) id reserved)
      before after (.Ok reply)) :
    after = before ∧ ∃ keys, Data.AllKeys (before.held entry) scope keys ∧
      reply.map some = keys.map fun key => before.held entry (scope, key) := by
  have ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry (.values scope))
      (Option.map id) reserved) before after (.Ok reply) := by rw [Option.map_id]; exact ends
  obtain ⟨same, found, finds, rfl⟩ := scan_truth ends
  exact ⟨same, finds⟩

/-- `state::list_keys`: each key of the scope, once. -/
theorem list_keys_truth {fails : Fails} {scope : d.Name} {reserved} {before after}
    {reply : List d.Name}
    (ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry (.keys scope)) id reserved)
      before after (.Ok reply)) :
    after = before ∧ Data.AllKeys (before.held entry) scope reply := by
  have ends : Ends (world fails) (once (k := d.kinds Unit) (.scan entry (.keys scope))
      (Option.map id) reserved) before after (.Ok reply) := by rw [Option.map_id]; exact ends
  obtain ⟨same, found, finds, rfl⟩ := scan_truth ends
  exact ⟨same, finds⟩

/-! ## What the engine checks -/

theorem no_law {k : Kinds} {Reply : Type} {run : Run (asks k) Reply} : ∀ law ∈ ([] : List Law), law.Holds run :=
  fun _ none => by cases none

theorem one_law {k : Kinds} {Reply : Type} {run : Run (asks k) Reply} {law : Law} (holds : law.Holds run) :
    ∀ one ∈ [law], one.Holds run := by
  intro one claimed
  cases claimed with
  | head => exact holds
  | tail _ none => cases none

theorem set_proven : Proven set
    [.read (name! "state:Entry"), .write (name! "state:Entry"), .call (name! "state::on-changed")]
    [.retry] :=
  ⟨⟨some_data, ⟨⟨((), ()), fun _ => false, false, ()⟩⟩⟩, fun _ request =>
    ⟨_, set_is request, within_changing _ _ _ _, one_law (changing_retry none ()
      fun _ _ new => .inr new)⟩⟩

/-- `state::update` keeps no law: to add one twice is to add two. -/
theorem update_proven : Proven update
    [.read (name! "state:Entry"), .write (name! "state:Entry"), .call (name! "state::on-changed")]
    [] :=
  ⟨⟨⟨some_data, Unit, Unit, fun _ _ => ((), ())⟩, ⟨⟨((), ()), fun _ => false, ()⟩⟩⟩, fun _ request =>
    ⟨_, update_is request, within_changing _ _ _ _, no_law⟩⟩

theorem swap_again (swap : state_decide.Swap d.Value) (held : Option d.Value) (value : d.Value)
    (new : (swapping swap held).2 = some value) :
    (swapping swap (some value)).2 = none ∨ (swapping swap (some value)).2 = some value := by
  have : value = swap.value := by
    cases allowed : allows swap held <;> simp [swapping, allowed, did] at new; exact new.symm
  subst this
  cases allowed : allows swap (some swap.value) <;> simp [swapping, allowed, did]

/-- What the worker registers: it can do only this, whatever it is answered, and it is safe to
try again. The engine writes this statement itself, from the registration. -/
theorem compare_and_set_proven : Proven compare_and_set
    [.read (name! "state:Entry"), .write (name! "state:Entry"), .call (name! "state::on-changed")]
    [.retry] :=
  ⟨⟨some_data, ⟨⟨((), ()), fun _ => false, ⟨none, (), false⟩⟩⟩⟩, fun _ request =>
    ⟨_, compare_and_set_is request, within_changing _ _ _ _, one_law (changing_retry none ()
      (swap_again request.swap))⟩⟩

theorem delete_proven : Proven delete
    [.read (name! "state:Entry"), .delete (name! "state:Entry"), .call (name! "state::on-changed")]
    [.retry] :=
  ⟨⟨some_data, ⟨⟨((), ()), fun _ => false⟩⟩⟩, fun _ request =>
    ⟨_, delete_is request, within_deleting request, one_law (deleting_retry request)⟩⟩

theorem only_reads {effect : Effect} (one : effect ∈ [Effect.read (name! "state:Entry")]) :
    ∃ entity, effect = .read entity := by
  cases one with
  | head => exact ⟨_, rfl⟩
  | tail _ none => cases none

theorem reads_one {k : Kinds} {question : Ask k}
    (one : question.touches = [.read (name! "state:Entry")]) :
    ∀ effect ∈ question.touches, effect ∈ [Effect.read (name! "state:Entry")] := by
  rw [one]; exact fun _ touched => touched

/-- What only reads can be tried again, and tells nobody anything. -/
theorem read_laws {k : Kinds} {Reply : Type} {run : Run (asks k) Reply}
    (within : Within [.read (name! "state:Entry")] run) : ∀ law ∈ [Law.retry, .silent], law.Holds run := by
  intro law claimed
  cases claimed with
  | head => exact .of_reads within fun _ => only_reads
  | tail _ claimed => cases claimed with
    | head => exact .silent_of_reads within fun _ => only_reads
    | tail _ none => cases none

theorem and_same {k : Kinds} {Reply : Type} {run : Run (asks k) Reply}
    (two : ∀ law ∈ [Law.retry, .silent], law.Holds run) (same : Law.sameReply.Holds run) :
    ∀ law ∈ [Law.retry, .sameReply, .silent], law.Holds run := by
  intro law claimed
  cases claimed with
  | head => exact two _ (.head _)
  | tail _ claimed => cases claimed with
    | head => exact same
    | tail _ claimed => cases claimed with
      | head => exact two _ (.tail _ (.head _))
      | tail _ none => cases none

/-- `state::get` reads one entry. A second call replies the same, and tells nobody. -/
theorem get_proven :
    Proven get [.read (name! "state:Entry")] [.retry, .sameReply, .silent] := by
  refine ⟨⟨some_data, ⟨⟨((), ()), fun _ => false⟩⟩⟩, fun d request => ?_⟩
  have within := within_once (k := d.kinds Unit) (read := id)
    (reserved := request.reserved request.place.1) (reads_one (question := Ask.read (k := d.kinds Unit) entry request.place) rfl)
  refine ⟨_, fun Memory provider memory => ask_is (k := d.kinds Unit) (.read entry request.place) id
    (request.reserved request.place.1) provider memory, within, and_same (read_laws within) ?_⟩
  intro s one two reply again first second
  unfold once at first second
  split at first
  · cases first; rw [ite_eq_left (by assumption)] at second; cases second; rfl
  · rw [ite_eq_right (by assumption)] at second
    cases first with
    | ask answers rest => cases answers with
      | unread gone => exact gone.elim
      | read => cases rest; cases second with
        | ask answers rest => cases answers with
          | unread gone => exact gone.elim
          | read => cases rest; rfl

theorem list_proven : Proven list [.read (name! "state:Entry")] [.retry, .silent] := by
  refine ⟨⟨some_data, ⟨⟨(), fun _ => false⟩⟩⟩, fun d request => ?_⟩
  have within := within_once (k := d.kinds Unit) (read := id)
    (reserved := request.reserved request.scope)
    (reads_one (question := Ask.scan (k := d.kinds Unit) entry (.values request.scope)) rfl)
  exact ⟨_, fun Memory provider memory => ask_is (k := d.kinds Unit)
    (.scan entry (.values request.scope)) id (request.reserved request.scope) provider memory, within,
    read_laws within⟩

theorem list_keys_proven : Proven list_keys [.read (name! "state:Entry")] [.retry, .silent] := by
  refine ⟨⟨some_data, ⟨⟨(), fun _ => false⟩⟩⟩, fun d request => ?_⟩
  have within := within_once (k := d.kinds Unit) (read := id)
    (reserved := request.reserved request.scope)
    (reads_one (question := Ask.scan (k := d.kinds Unit) entry (.keys request.scope)) rfl)
  exact ⟨_, fun Memory provider memory => ask_is (k := d.kinds Unit)
    (.scan entry (.keys request.scope)) id (request.reserved request.scope) provider memory, within,
    read_laws within⟩

/-- A scan that a second call would find the same of replies the same. -/
theorem scan_same {query : Data.Query d} {say : query.Found → Answer}
    (same : ∀ held one two, query.Finds held one → query.Finds held two → say one = say two) :
    Law.sameReply.Holds (once (k := d.kinds Unit) (.scan entry query) (Option.map say) false) := by
  intro s one two reply again first second
  have found : ∀ {before after : Store (d.kinds Unit)} {reply}, Ends (world steady)
      (once (k := d.kinds Unit) (.scan entry query) (Option.map say) false) before after reply →
      (∃ found, query.Finds (before.held entry) found) → ∃ said, reply = .Ok said := by
    intro before after reply ends there
    cases ends with
    | ask answers rest => cases answers with
      | scan => cases rest; exact ⟨_, rfl⟩
      | unscanned gone => exact absurd there (by simpa [steady] using gone)
  by_cases there : ∃ found, query.Finds (s.held entry) found
  · obtain ⟨_, rfl⟩ := found first there
    obtain ⟨rfl, _, finds, rfl⟩ := scan_truth first
    obtain ⟨_, rfl⟩ := found second there
    obtain ⟨-, _, finds', rfl⟩ := scan_truth second
    rw [same _ _ _ finds finds']
  · cases first with
    | ask answers rest => cases answers with
      | scan finds => exact absurd ⟨_, finds⟩ there
      | unscanned => cases rest; cases second with
        | ask answers rest => cases answers with
          | scan finds => exact absurd ⟨_, finds⟩ there
          | unscanned => cases rest; rfl

theorem names_same {reserved : Reserved d} {held} {one two : List d.Name}
    (first : Data.Query.Finds .names held one) (second : Data.Query.Finds .names held two) :
    groups d reserved one = groups d reserved two := by
  obtain ⟨perm, sorted⟩ := groups_are reserved one
  obtain ⟨perm', sorted'⟩ := groups_are reserved two
  have same : one.Perm two := same_ones _ _ first.1 second.1 fun scope =>
    (first.2 scope).trans (second.2 scope).symm
  exact (one_order (perm.trans ((same.filter _).trans perm'.symm))
    (fun _ _ _ _ => name_one _ _) (sorted (names_apart first.1)) (sorted' (names_apart second.1)))

theorem sizes_same {held} {one two : List (d.Name × Nat)}
    (first : Data.Query.Finds .sizes held one) (second : Data.Query.Finds .sizes held two) :
    one.Perm two :=
  same_ones _ _ (.of_map _ first.1) (.of_map _ second.1) fun entry =>
    (first.2 entry.1 entry.2).trans (second.2 entry.1 entry.2).symm

theorem size_one {sizes : List (d.Name × Nat)} (once : (sizes.map Prod.fst).Nodup) :
    ∀ p ∈ sizes, ∀ q ∈ sizes, d.before p.1 q.1 = true → d.before q.1 p.1 = true → p = q :=
  fun p here q there one two => List.inj_on_of_nodup_map once here there (name_one _ _ one two)

theorem list_groups_proven :
    Proven list_groups [.read (name! "state:Entry")] [.retry, .sameReply, .silent] := by
  refine ⟨⟨some_data, ⟨fun _ => false⟩⟩, fun d reserved => ?_⟩
  have within := within_once (k := d.kinds Unit) (read := Option.map (groups d reserved))
    (reserved := false) (reads_one (question := Ask.scan (k := d.kinds Unit) entry .names) rfl)
  exact ⟨_, fun Memory provider memory => (congrArg ended (list_is (k := d.kinds Unit)
    (before := d.before) (hidden := reserved) d.links (fun _ _ => rfl) (fun _ => rfl)
    (.scan entry .names) id provider memory)).trans (ended_ok _), within,
    and_same (read_laws within) (scan_same fun _ _ _ => names_same)⟩

theorem scopes_proven :
    Proven scopes [.read (name! "state:Entry")] [.retry, .sameReply, .silent] := by
  refine ⟨⟨some_data, ⟨fun _ => false⟩⟩, fun d reserved => ?_⟩
  have within := within_once (k := d.kinds Unit) (read := Option.map (counted d reserved))
    (reserved := false) (reads_one (question := Ask.scan (k := d.kinds Unit) entry .sizes) rfl)
  refine ⟨_, fun Memory provider memory => (congrArg ended (list_is (k := d.kinds Unit)
    (before := fun p q => d.before p.1 q.1) (hidden := fun scope => reserved scope.1) scope_links
    (fun _ _ => rfl) (fun _ => rfl)
    (.scan entry .sizes) id provider memory)).trans (ended_ok _), within,
    and_same (read_laws within) (scan_same fun held one two first second => ?_)⟩
  obtain ⟨perm, sorted⟩ := counted_are reserved one
  obtain ⟨perm', sorted'⟩ := counted_are reserved two
  have counts := counts (reserved := reserved) first perm
  exact (one_order (perm.trans (((sizes_same first second).filter _).trans perm'.symm))
    (size_one counts.1) (sorted (sizes_apart first.1).1) (sorted' (sizes_apart second.1).1))

theorem scope_options_proven :
    Proven scope_options [.read (name! "state:Entry")] [.retry, .sameReply, .silent] := by
  refine ⟨⟨some_data, ⟨⟨fun _ => false, ⟨⟨0, Nat.two_pow_pos _⟩⟩⟩⟩⟩, fun d ⟨reserved, most⟩ => ?_⟩
  have within := within_once (k := d.kinds Unit)
    (read := Option.map fun found => (biggest d reserved found).take most.val)
    (reserved := false) (reads_one (question := Ask.scan (k := d.kinds Unit) entry .sizes) rfl)
  refine ⟨once (k := d.kinds Unit) (.scan entry .sizes)
      (Option.map fun found => (biggest d reserved found).take most.val) false,
    fun Memory provider memory => list_first_is (k := d.kinds Unit)
    (private_ := hides_scope d) (reserved := reserved) (before := most_first d) (hidden := fun scope => reserved scope.1) most_links most_is
    (fun _ => rfl) (.scan entry .sizes) id most provider memory, within,
    and_same (read_laws within) (scan_same fun held one two first second => ?_)⟩
  obtain ⟨perm, sorted⟩ := biggest_are reserved one
  obtain ⟨perm', sorted'⟩ := biggest_are reserved two
  have counts := counts (reserved := reserved) first perm
  have := one_order (perm.trans (((sizes_same first second).filter _).trans perm'.symm))
    (fun p here q there one two => by
      by_cases same : p.1 = q.1
      · exact List.inj_on_of_nodup_map counts.1 here there same
      · have apart := (sizes_apart (d := d) (sizes := [p, q]) (by simp [same])).2
        exact absurd (one.trans two.symm) (List.pairwise_pair.1 apart))
    (sorted (sizes_apart first.1).2) (sorted' (sizes_apart second.1).2)
  exact congrArg (List.take most.val) this

/-- `state::barrier` changes one entry. An arrival counts, so it keeps no law. -/
theorem barrier_proven : Proven barrier
    [.read (name! "state:Entry"), .write (name! "state:Entry")] [] :=
  ⟨⟨⟨some_data, Unit, Unit, fun _ _ => ((), none)⟩, ⟨(((), ()), ())⟩⟩, fun b request =>
    ⟨_, fun Memory provider memory => ask_is (k := b.data.kinds b.Decision)
      (.update entry request.1 (b.arrive request.2)) id false provider memory,
      within_once fun _ touched => touched, no_law⟩⟩

/-- It touches nothing, so it keeps every law. -/
theorem on_changed_proven : Proven on_changed [] [.retry, .sameReply, .silent] := by
  refine ⟨⟨Unit, ⟨()⟩⟩, fun _ event => ⟨.done event, ?_, .done _, fun law _ => .of_done event law⟩⟩
  intro _ _ _
  simp [on_changed, state_decide.on_changed, ended, Run.with]; rfl

end State
