import Functions
import Iii.System

/-!
# Many callers of `state::compare-and-set` at once

What holds however the calls of any number of callers fall between each other, with answers that get
lost, callers that stop anywhere and callers that ask again. All of it is about one store that goes
on. A worker that is killed forgets what it had not saved: `README.md` says for how long.
-/

namespace State

open Iii Aeneas Aeneas.Std

variable {d : Data}

/-- `state` counts a stored `null` as nothing there, except for `create`. -/
def empty : Option d.Value → Bool
  | none => true
  | some value => d.is_null value

abbrev SwapReply (d : Data) := Refusable (state_decide.Swapped d.Value)
@[reducible] def swapKinds (d : Data) : Kinds :=
  d.kinds (state_decide.kept.Done d.Value (Option d.Value))

/-- The entry has the value now. -/
abbrev swapped : SwapReply d := .Ok ⟨true, none⟩
/-- It has not, and this is what it holds. -/
abbrev kept (current : Option d.Value) : SwapReply d := .Ok ⟨false, some (current.getD d.null)⟩
/-- The store gave no answer. -/
abbrev unheard : SwapReply d := .Err (.Store ())

/-- The entry of a place. -/
abbrev Held (store : Store (swapKinds d)) (place : d.Name × d.Name) : Option d.Value :=
  store.held entry place

/-- One step of the store that replaced `old`, and one that kept `held`. -/
abbrev yes (old : Option d.Value) : state_decide.kept.Done d.Value (Option d.Value) :=
  ⟨old, none, true, true, none⟩
abbrev no (held : Option d.Value) : state_decide.kept.Done d.Value (Option d.Value) :=
  ⟨none, held, false, false, none⟩

/-- What a claim makes of the answer to its step. -/
abbrev tells (place : d.Name × d.Name) (value : d.Value) :
    Says (swapKinds d) (state_decide.Swapped d.Value) := fun done order =>
  if done.stepped then (some (place, stored done.old value order), ⟨true, none⟩)
  else (none, ⟨false, some (done.seen.getD d.null)⟩)

/-- One step of the store, in full. -/
theorem store_answers {fails : Fails} {place : d.Name × d.Name} {swap : state_decide.Swap d.Value}
    {before after : Store (swapKinds d)} {answer}
    (answers : Answers fails (.update entry place (swapping swap)) before after answer) :
    (allows swap (Held before place) = true ∧ after = before.put entry place (some swap.value) ∧
      ((∃ order, answer = some (yes (Held before place), order)) ∨ fails.loses ∧ answer = none)) ∨
    (allows swap (Held before place) = false ∧ after = before ∧
      ((∃ order, answer = some (no (Held before place), order)) ∨ fails.loses ∧ answer = none)) ∨
    (fails.away ∧ after = before ∧ answer = none) := by
  have step : (allows swap (Held before place) = true ∧
        swapping swap (Held before place) = (yes (Held before place), some swap.value)) ∨
      (allows swap (Held before place) = false ∧
        swapping swap (Held before place) = (no (Held before place), none)) := by
    cases allowed : allows swap (Held before place) <;> simp [swapping, allowed, did]
  cases answers with
  | update order =>
    rcases step with ⟨allowed, step⟩ | ⟨refused, step⟩
    · exact .inl ⟨allowed, by rw [step]; rfl, .inl ⟨order, by rw [step]⟩⟩
    · exact .inr (.inl ⟨refused, by rw [step]; rfl, .inl ⟨order, by rw [step]⟩⟩)
  | away gone => exact .inr (.inr ⟨gone, rfl, rfl⟩)
  | lost loses =>
    rcases step with ⟨allowed, step⟩ | ⟨refused, step⟩
    · exact .inl ⟨allowed, by rw [step]; rfl, .inr ⟨loses, rfl⟩⟩
    · exact .inr (.inl ⟨refused, by rw [step]; rfl, .inr ⟨loses, rfl⟩⟩)

theorem swaps {fails : Fails} {place : d.Name × d.Name} {swap : state_decide.Swap d.Value}
    {before : Store (swapKinds d)} (order : Option U64)
    (allowed : allows swap (Held before place) = true) :
    Answers fails (.update entry place (swapping swap)) before
      (before.put entry place (some swap.value)) (some (yes (Held before place), order)) := by
  have := Answers.update (fails := fails) (entity := entry) (place := place)
    (step := swapping swap) (store := before) order
  simpa [swapping, did, allowed, Store.write] using this

theorem keeps {fails : Fails} {place : d.Name × d.Name} {swap : state_decide.Swap d.Value}
    {before : Store (swapKinds d)} (order : Option U64)
    (refused : allows swap (Held before place) = false) :
    Answers fails (.update entry place (swapping swap)) before before
      (some (no (Held before place), order)) := by
  have := Answers.update (fails := fails) (entity := entry) (place := place)
    (step := swapping swap) (store := before) order
  simpa [swapping, did, refused, Store.write] using this

/-! ## One winner -/

/-- A claim: store `value` if nothing is there. -/
def claim (place : d.Name × d.Name) (value : d.Value) : SwapRequest d :=
  ⟨place, fun _ => false, ⟨none, value, false⟩⟩

theorem claim_allows (place : d.Name × d.Name) (value : d.Value) (held : Option d.Value) :
    allows (claim place value).swap held = empty held := by
  cases held <;> simp [claim, allows, empty]

/-- A claim asks for its one step first. -/
theorem claim_asks (place : d.Name × d.Name) (value : d.Value) :
    comparing (claim place value) =
      .ask (.update entry place (swapping (claim place value).swap)) (announce (tells place value)) := by
  simp only [comparing, claim]; rfl

/-- A system of calls of this function. -/
abbrev Calls (d : Data) :=
  System (asks (swapKinds d)) (SwapReply d) (Store (swapKinds d))

/-- Where a claim of `mine` can be when `winner` holds the entry (`none`: nobody does). -/
def Fits (place : d.Name × d.Name) (mine : d.Value) (won : Prop) (winner : Option d.Value)
    (run : Run (asks (swapKinds d)) (SwapReply d)) : Prop :=
  run = comparing (claim place mine) ∨
  run = .done unheard ∨
  (won ∧ ((∃ old order, run = announce (tells place mine) (some (yes old, order))) ∨
    run = .done swapped)) ∨
  (∃ value, winner = some value ∧ run = .done (kept (some value)))

/-- Any number of callers claim one empty entry, each with a value that is not `null`. -/
structure Race (place : d.Name × d.Name) (values : Nat → d.Value) (fails : Fails)
    (system : Calls d) : Prop where
  real : ∀ i, d.is_null (values i) = false
  reached : ∃ start, empty (Held start place) = true ∧
    System.Reaches (world fails) ⟨start, fun i => comparing (claim place (values i))⟩ system

/-- Nobody has it and nobody was told so, or exactly one does and everyone who was told
anything was told that. -/
def Settled (place : d.Name × d.Name) (values : Nat → d.Value) (system : Calls d) : Prop :=
  (empty (Held system.state place) = true ∧
    ∀ i, Fits place (values i) False none (system.runs i)) ∨
  (∃ w, Held system.state place = some (values w) ∧
    ∀ i, Fits place (values i) (i = w) (some (values w)) (system.runs i))

theorem race_settled {place : d.Name × d.Name} {values : Nat → d.Value} {fails : Fails}
    {system : Calls d} (race : Race place values fails system) :
    Settled place values system := by
  obtain ⟨real, start, free, reached⟩ := race
  refine reached.invariant (.inl ⟨free, fun i => .inl rfl⟩) ?_
  intro a b settled step
  cases step with | @mk i question next after answer runs answers => ?_
  have start_ask : comparing (claim place (values i)) =
      .ask (.update entry place (swapping (claim place (values i)).swap)) (announce (tells place (values i))) := claim_asks _ _
  -- Any other run fits still, when the entry gets its winner.
  have others : ∀ {j first}, Fits place (values j) False none (a.runs j) →
      Fits place (values j) (j = first) (some (values first)) (a.runs j) := by
    intro j first fits
    rcases fits with h | h | ⟨no, _⟩ | ⟨_, no, _⟩
    · exact .inl h
    · exact .inr (.inl h)
    · exact no.elim
    · cases no
  rcases settled with ⟨free, fits⟩ | ⟨first, held, fits⟩
  · rcases fits i with h | h | ⟨no, _⟩ | ⟨_, no, _⟩
    · rw [runs, start_ask] at h
      injection h with hq hn
      subst hq; cases hn
      rcases store_answers answers with ⟨_, rfl, said⟩ | ⟨refused, _⟩ | ⟨_, rfl, rfl⟩
      · right
        refine ⟨i, by simp [Held, Store.put_held, claim], fun j => ?_⟩
        by_cases ji : j = i
        · subst ji; simp only [ite_true]
          rcases said with ⟨order, rfl⟩ | ⟨_, rfl⟩
          · exact .inr (.inr (.inl ⟨by trivial, .inl ⟨_, _, rfl⟩⟩))
          · exact .inr (.inl rfl)
        · show Fits place _ _ _ (if j = i then _ else a.runs j)
          rw [ite_eq_right ji]; exact others (fits j)
      · rw [claim_allows, free] at refused; cases refused
      · left
        refine ⟨free, fun j => ?_⟩
        by_cases ji : j = i
        · subst ji; simp only [ite_true]; exact .inr (.inl rfl)
        · simp only [ji, ite_false]; exact fits j
    · rw [runs] at h; cases h
    · exact no.elim
    · cases no
  · have taken : empty (some (values first)) = false := real first
    have stays : ∀ {state : Store (swapKinds d)} {run},
        Held state place = some (values first) →
        Fits place (values i) (i = first) (some (values first)) run →
        Settled place values ⟨state, fun j => if j = i then run else a.runs j⟩ := by
      intro state run held' fit
      right
      refine ⟨first, held', fun j => ?_⟩
      by_cases ji : j = i
      · subst ji; simp only [ite_true]; exact fit
      · simp only [ji, ite_false]; exact fits j
    rcases fits i with h | h | ⟨won, ⟨old, order, h⟩ | h⟩ | ⟨value, _, h⟩
    · rw [runs, start_ask] at h
      injection h with hq hn
      subst hq; cases hn
      rcases store_answers answers with ⟨allowed, _⟩ | ⟨_, rfl, said⟩ | ⟨_, rfl, rfl⟩
      · rw [claim_allows, held, taken] at allowed; cases allowed
      · rcases said with ⟨order, rfl⟩ | ⟨_, rfl⟩
        · rw [held]; exact stays held (.inr (.inr (.inr ⟨_, rfl, rfl⟩)))
        · exact stays held (.inr (.inl rfl))
      · exact stays held (.inr (.inl rfl))
    · rw [runs] at h; cases h
    · rw [runs] at h
      injection h with hq hn
      subst hq; cases hn
      cases answers with
      | call => exact stays held (.inr (.inr (.inl ⟨won, .inr rfl⟩)))
    · rw [runs] at h; cases h
    · rw [runs] at h; cases h

/-- **One winner.** Under every schedule, crash and retry, at most one caller is told that it
got the entry. -/
theorem one_winner {place : d.Name × d.Name} {values : Nat → d.Value} {fails : Fails}
    {system : Calls d} (race : Race place values fails system) {i j : Nat}
    (first : system.runs i = .done swapped) (second : system.runs j = .done swapped) :
    i = j := by
  rcases race_settled race with ⟨_, fits⟩ | ⟨w, _, fits⟩
  · rcases fits i with h | h | ⟨no, _⟩ | ⟨_, no, _⟩
    · rw [first] at h; rw [claim_asks] at h; cases h
    · rw [first] at h; injection h with h; cases h
    · exact no.elim
    · cases no
  · have is_winner : ∀ k, system.runs k = .done swapped → k = w := by
      intro k done
      rcases fits k with h | h | ⟨won, _⟩ | ⟨_, _, h⟩
      · rw [done] at h; rw [claim_asks] at h; cases h
      · rw [done] at h; injection h with h; cases h
      · exact won
      · rw [done] at h; injection h with h; cases h
    rw [is_winner i first, is_winner j second]

/-- Whether a reply says that the entry holds `mine`. -/
def saysMine (mine : d.Value) : SwapReply d → Option Bool
  | .Ok ⟨true, _⟩ => some true
  | .Ok ⟨false, some current⟩ => some (d.same current mine)
  | .Ok ⟨false, none⟩ => none
  | .Err _ => none

/-- **A lost reply.** A caller that asks again learns the truth: the reply says that the entry
is its own exactly when the entry holds its value, also when an earlier try had won and nobody
heard of it. The values must tell the callers apart. -/
theorem retry_tells_the_truth {place : d.Name × d.Name} {values : Nat → d.Value} {fails : Fails}
    {system : Calls d} (same_self : ∀ value, d.same value value = true)
    (race : Race place values fails system) {i : Nat} {reply : SwapReply d}
    (done : system.runs i = .done reply) {answer : Bool}
    (said : saysMine (values i) reply = some answer) :
    ∃ held, Held system.state place = some held ∧ d.same held (values i) = answer := by
  rcases race_settled race with ⟨_, fits⟩ | ⟨w, held, fits⟩
  · rcases fits i with h | h | ⟨no, _⟩ | ⟨_, no, _⟩
    · rw [done] at h; rw [claim_asks] at h; cases h
    · rw [done] at h; injection h with h; subst h; simp [saysMine] at said
    · exact no.elim
    · cases no
  · refine ⟨_, held, ?_⟩
    rcases fits i with h | h | ⟨won, ⟨_, _, h⟩ | h⟩ | ⟨value, same, h⟩
    · rw [done] at h; rw [claim_asks] at h; cases h
    · rw [done] at h; injection h with h; subst h; simp [saysMine] at said
    · rw [done] at h; cases h
    · rw [done] at h; injection h with h; subst h
      simp [saysMine] at said; subst said; subst won; exact same_self _
    · rw [done] at h; injection h with h; subst h
      cases same; simpa [saysMine] using said

/-! ## What does not hold -/

/-- It takes the two calls apart: a claim of a free entry, and the same claim again. -/
theorem claims_twice (place : d.Name × d.Name) (value : d.Value) (order : Option U64)
    (real : d.is_null value = false) :
    ∃ free taken, Ends (world steady) (comparing (claim place value))
        free taken swapped ∧
      Ends (world steady) (comparing (claim place value))
        taken taken (kept (some value)) := by
  have run : comparing (claim place value) =
      .ask (.update entry place (swapping (claim place value).swap)) (announce (tells place value)) := claim_asks _ _
  let free : Store (swapKinds d) := ⟨fun _ _ => none, []⟩
  let taken : Store (swapKinds d) :=
    { free.put entry place (some value) with
      told := [(onChanged, (place, stored none value order))] }
  have held : Held taken place = some value := by simp [Held, taken, Store.put]
  refine ⟨free, taken, ?_, ?_⟩ <;> rw [run]
  · exact .ask (swaps order (by rw [claim_allows]; rfl)) (.ask (.call ()) (.done _ _))
  · refine .ask (keeps order (by rw [claim_allows, held]; exact real)) ?_
    rw [held]; exact .done _ _

/-- **It does not reply the same twice.** The first claim is told `swapped`, and the same claim
again is told that the entry is taken. -/
theorem reply_changes (place : d.Name × d.Name) (value : d.Value) (order : Option U64)
    (real : d.is_null value = false) :
    ¬ Law.sameReply.Holds (comparing (claim place value)) := by
  intro law
  obtain ⟨_, _, first, second⟩ := claims_twice place value order real
  cases law _ _ _ _ _ first second

/-- **It can announce again.** To write the value that is there already is a change each time. -/
theorem announces_again (place : d.Name × d.Name) (value : d.Value) (order : Option U64)
    (same_self : d.same value value = true) :
    ¬ Law.silent.Holds
      (comparing ⟨place, fun _ => false, ⟨some value, value, false⟩⟩) := by
  intro law
  have once : ∀ s : Store (swapKinds d), Held s place = some value →
      ∃ t : Store (swapKinds d), Held t place = some value ∧
        t.told = (onChanged, (place, stored (some value) value order)) :: s.told ∧
        Ends (world steady) (comparing ⟨place, fun _ => false, ⟨some value, value, false⟩⟩)
          s t swapped := by
    intro s held
    have allows : allows (⟨some value, value, false⟩ : state_decide.Swap d.Value) (Held s place) = true := by
      rw [held]; simp [allows, same_self]
    refine ⟨{ s.put entry place (some value) with
        told := (onChanged, (place, stored (Held s place) value order)) :: s.told },
      by simp [Held, Store.put], by rw [held], ?_⟩
    have run : comparing ⟨place, fun _ => false, ⟨some value, value, false⟩⟩ =
        .ask (.update entry place (swapping (⟨some value, value, false⟩ : state_decide.Swap d.Value)))
          (announce (tells place value)) := by simp only [comparing]; rfl
    rw [run]
    exact .ask (swaps order allows) (.ask (.call ()) (.done _ _))
  obtain ⟨one, held, _, first⟩ := once ⟨fun _ _ => some value, []⟩ rfl
  obtain ⟨two, _, told, second⟩ := once one held
  have := law _ _ _ _ _ first second
  rw [told] at this
  exact absurd (congrArg List.length this) (by simp)

/-- **Why the value of a claim must not be `null`:** a stored `null` counts as nothing there, so
two callers that claim with `null` are both told that they won. -/
theorem null_has_two_winners (place : d.Name × d.Name) (null : d.Value) (order : Option U64)
    (is_null : d.is_null null = true) :
    ∃ system : Calls d, System.Reaches (world steady)
      ⟨⟨fun _ _ => none, []⟩, fun _ => comparing (claim place null)⟩ system ∧
      system.runs 0 = .done swapped ∧ system.runs 1 = .done swapped := by
  -- One caller, from an entry that counts as free to one that still does.
  have wins : ∀ (system : Calls d) i,
      system.runs i = comparing (claim place null) →
      empty (Held system.state place) = true →
      ∃ after, System.Reaches (world steady) system after ∧ after.runs i = .done swapped ∧
        (∀ j, j ≠ i → after.runs j = system.runs j) ∧ empty (Held after.state place) = true := by
    intro system i runs free
    let old := Held system.state place
    let wrote : Calls d :=
      ⟨system.state.put entry place (some null), fun j =>
        if j = i then announce (tells place null) (some (yes old, order)) else system.runs j⟩
    let told : Calls d :=
      ⟨{ wrote.state with
          told := (onChanged, (place, stored old null order)) :: wrote.state.told }, fun j =>
        if j = i then .done swapped else wrote.runs j⟩
    have first : System.Step (world steady) system wrote :=
      System.Step.mk (world := world steady) (system := system) (i := i)
        (question := .update entry place (swapping (claim place null).swap))
        (next := announce (tells place null)) (answer := some (yes old, order))
        (by rw [runs]; exact claim_asks _ _)
        (swaps (swap := (claim place null).swap) order (by rw [claim_allows]; exact free))
    have second : System.Step (world steady) wrote told :=
      System.Step.mk (world := world steady) (system := wrote) (i := i)
        (question := .call onChanged (place, stored old null order)) (next := fun _ => .done swapped)
        (answer := ()) (ite_eq_left rfl)
        (Answers.call (k := (swapKinds d)) (fails := steady) (store := wrote.state) ())
    refine ⟨told, .step (.step .start first) second, ite_eq_left rfl, ?_, ?_⟩
    · intro j other; simp [told, wrote, other]
    · have : Held told.state place = some null := by simp [Held, told, wrote, Store.put]
      rw [this]; exact is_null
  obtain ⟨one, reached, done, others, free⟩ :=
    wins ⟨⟨fun _ _ => none, []⟩, fun _ => comparing (claim place null)⟩ 0 rfl rfl
  obtain ⟨two, more, done', others', _⟩ := wins one 1 (others 1 (by decide)) free
  exact ⟨two, reached.trans more, by rw [others' 0 (by decide)]; exact done, done'⟩

end State
