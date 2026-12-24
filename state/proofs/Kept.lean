import Entry

/-!
# The store does what it is asked

`kv_keeps` is what the engine checks: whatever is asked of the entries, the Rust of the store never
panics, and answers and holds what the world of the proofs says. `step_is` is the same of any step
of the Rust, with what the disk is owed for it.
-/

open Iii Aeneas Aeneas.Std Result

namespace State

variable {d : Data} {V T : Type}

/-- The least there can be, so that no claim is about nothing. -/
def some_data : Data where
  Value := Unit
  is_null _ := false
  same _ _ := true
  null := ()
  Name := Unit
  same_name := inferInstance
  before _ _ := false
  links _ _ _ _ := id
  apart _ _ other := absurd rfl other
  shuffle := id
  shuffled _ := .refl _

theorem ended_ok (reply : T) : ended (ok reply) = some reply := by simp [ended]

/-! ## Maps -/

theorem at_name_mem {map : List (d.Name × V)} {which : d.Name} :
    at_name map which ≠ none ↔ which ∈ map.map Prod.fst := by
  induction map with
  | nil => simp [at_name]
  | cons entry rest ih =>
    obtain ⟨one, value⟩ := entry
    by_cases same : one = which
    · simp [at_name, same]
    · simp only [at_name, same, ite_false, ih, List.map_cons, List.mem_cons]
      exact ⟨.inr, fun h => h.resolve_left fun h => same h.symm⟩

theorem at_name_none {map : List (d.Name × V)} {which : d.Name} :
    at_name map which = none ↔ which ∉ map.map Prod.fst := by
  rw [← at_name_mem]; simp

theorem at_name_add {map : List (d.Name × V)} {one : d.Name} (value : V)
    (new : at_name map one = none) (which : d.Name) :
    at_name (map ++ [(one, value)]) which = if which = one then some value else at_name map which := by
  induction map with
  | nil => simp only [List.nil_append, at_name, eq_comm]
  | cons entry rest ih =>
    obtain ⟨other, held⟩ := entry
    by_cases first : other = one
    · simp [at_name, first] at new
    · simp only [at_name, first, ite_false] at new
      by_cases same : other = which
      · subst same; simp [at_name, first]
      · simp [at_name, same, ih new]

theorem at_name_with {map : List (d.Name × V)} {one : d.Name} (value : V)
    (there : at_name map one ≠ none) (which : d.Name) :
    at_name (with_name map one value) which = if which = one then some value else at_name map which := by
  induction map with
  | nil => simp [at_name] at there
  | cons entry rest ih =>
    obtain ⟨other, held⟩ := entry
    simp only [with_name, List.map_cons] at ih ⊢
    by_cases first : other = one
    · subst first
      by_cases same : which = other
      · simp [at_name, same]
      · simp only [ite_true, at_name, same, Ne.symm same, ite_false]
        clear ih there
        induction rest with
        | nil => rfl
        | cons entry rest ih =>
          obtain ⟨third, held'⟩ := entry
          by_cases again : third = other
          · simp [again, at_name, Ne.symm same, ih]
          · simp [again, at_name, ih]
    · simp only [at_name, first, ite_false] at there ⊢
      by_cases same : other = which
      · subst same; simp [first]
      · simp [same, ih there]

theorem at_name_without (map : List (d.Name × V)) (one which : d.Name) :
    at_name (without_name map one) which = if which = one then none else at_name map which := by
  induction map with
  | nil => simp [without_name, at_name]
  | cons entry rest ih =>
    obtain ⟨other, held⟩ := entry
    simp only [without_name] at ih ⊢
    by_cases first : other = one
    · subst first
      by_cases same : which = other
      · simp [same] at ih ⊢; exact ih
      · simp [same, at_name, Ne.symm same] at ih ⊢; exact ih
    · by_cases same : other = which
      · subst same; simp [first, at_name]
      · simp [first, at_name, same] at ih ⊢; exact ih

theorem with_names (map : List (d.Name × V)) (one : d.Name) (value : V) :
    (with_name map one value).map Prod.fst = map.map Prod.fst := by
  induction map with
  | nil => rfl
  | cons entry rest ih =>
    simp only [with_name, List.map_cons, List.map_map] at ih ⊢
    rw [ih]; split <;> simp_all

theorem without_names (map : List (d.Name × V)) (one : d.Name) :
    ((without_name map one).map Prod.fst).Sublist (map.map Prod.fst) :=
  List.Sublist.map _ List.filter_sublist

/-- The entry of a name that the map has. -/
theorem at_name_entry {map : List (d.Name × V)} {which : d.Name} {value : V}
    (there : at_name map which = some value) : (which, value) ∈ map := by
  induction map with
  | nil => simp [at_name] at there
  | cons entry rest ih =>
    obtain ⟨one, held⟩ := entry
    by_cases same : one = which
    · simp [at_name, same] at there; simp [same, there]
    · simp only [at_name, same, ite_false] at there; exact .tail _ (ih there)

theorem at_name_of {map : List (d.Name × V)} (once : (map.map Prod.fst).Nodup) {which : d.Name}
    {value : V} (there : (which, value) ∈ map) : at_name map which = some value := by
  induction map with
  | nil => cases there
  | cons entry rest ih =>
    obtain ⟨one, held⟩ := entry
    simp only [List.map_cons, List.nodup_cons] at once
    rcases List.mem_cons.1 there with same | there
    · cases same; simp [at_name]
    · have : one ≠ which := fun same => once.1 (same ▸ List.mem_map_of_mem (f := Prod.fst) there)
      simp only [at_name, this, ite_false]; exact ih once.2 there

/-! ## What the store has -/

/-- Each scope is there once and holds something, and each of its keys is there once. -/
structure Good (memory : Memory d) : Prop where
  scopes : (memory.map Prod.fst).Nodup
  holds : ∀ entry ∈ memory, entry.2 ≠ []
  keys : ∀ entry ∈ memory, (entry.2.map Prod.fst).Nodup

/-- The entry of a scope and a key. -/
def holds (memory : Memory d) (place : d.Name × d.Name) : Option d.Value :=
  (at_name memory place.1).bind fun scope => at_name scope place.2

theorem Good.start : Good ([] : Memory d) := ⟨.nil, by simp, by simp⟩

theorem Good.added {memory : Memory d} (good : Good memory) {scope : d.Name} {entries : Scope d}
    (new : at_name memory scope = none) (some_ : entries ≠ []) (once : (entries.map Prod.fst).Nodup) :
    Good (memory ++ [(scope, entries)]) := by
  refine ⟨?_, ?_, ?_⟩
  · rw [List.map_append, List.nodup_append]
    refine ⟨good.scopes, by simp, fun a mem b last => ?_⟩
    obtain rfl : b = scope := by simpa using last
    rintro rfl; exact at_name_none.1 new mem
  · intro entry mem
    rcases List.mem_append.1 mem with mem | mem
    · exact good.holds _ mem
    · obtain rfl : entry = (scope, entries) := by simpa using mem
      exact some_
  · intro entry mem
    rcases List.mem_append.1 mem with mem | mem
    · exact good.keys _ mem
    · obtain rfl : entry = (scope, entries) := by simpa using mem
      exact once

theorem Good.changed {memory : Memory d} (good : Good memory) {scope : d.Name} {entries : Scope d}
    (some_ : entries ≠ []) (once : (entries.map Prod.fst).Nodup) :
    Good (with_name memory scope entries) := by
  have either : ∀ entry ∈ with_name memory scope entries, entry ∈ memory ∨ entry.2 = entries := by
    intro entry mem
    obtain ⟨old, there, rfl⟩ := List.mem_map.1 mem
    split
    · exact .inr rfl
    · exact .inl there
  refine ⟨by rw [with_names]; exact good.scopes, fun entry mem => ?_, fun entry mem => ?_⟩
  · rcases either entry mem with there | same
    · exact good.holds _ there
    · rw [same]; exact some_
  · rcases either entry mem with there | same
    · exact good.keys _ there
    · rw [same]; exact once

theorem Good.closed {memory : Memory d} (good : Good memory) (scope : d.Name) :
    Good (without_name memory scope) :=
  ⟨good.scopes.sublist (without_names _ _), fun _ mem => good.holds _ (List.mem_filter.1 mem).1,
    fun _ mem => good.keys _ (List.mem_filter.1 mem).1⟩

theorem without_with (map : List (d.Name × V)) (one : d.Name) (value : V) :
    without_name (with_name map one value) one = without_name map one := by
  induction map with
  | nil => rfl
  | cons entry rest ih =>
    simp only [with_name, without_name, List.map_cons, List.filter_cons] at ih ⊢
    by_cases same : entry.1 = one
    · simpa [same] using ih
    · simpa [same] using ih

/-- What a step leaves of its entry. -/
def left (was : Option V) : state_decide.kept.Next V → Option V
  | .Keep => was
  | .Put value => some value
  | .Take => none

/-- **Any step of the Rust**, in one go: it ends without a panic, it says what was there, only its
own entry changes, and when it says that the scope has not changed, nothing has. -/
theorem step_is {S A : Type} (rust : state_decide.kept.Step S d.Value A) (one : S)
    {memory : Memory d} (good : Good memory) (scope key : d.Name) {next}
    (ends : rust.next one (holds memory (scope, key)) = ok next) :
    ∃ after, state_decide.kept.step (entries d) (no_entries d) (scope_map d) rust memory scope key one =
        ok ((did (holds memory (scope, key)) next).1, after) ∧ Good after ∧
      (∀ place, holds after place =
        if place = (scope, key) then left (holds memory (scope, key)) next.1 else holds memory place) ∧
      ((did (holds memory (scope, key)) next).1.changed = false → after = memory) := by
  obtain ⟨next, seen⟩ := next
  have apart : ∀ {place : d.Name × d.Name}, place.1 ≠ scope → place ≠ (scope, key) :=
    fun other same => other (same ▸ rfl)
  cases has : at_name memory scope with
  | none =>
    have empty : holds memory (scope, key) = none := by simp [holds, has]
    rw [empty] at ends ⊢
    cases next with
    | Keep =>
      refine ⟨memory, by simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did],
        good, fun place => ?_, fun _ => rfl⟩
      split
      · rename_i same; rw [same, empty]; rfl
      · rfl
    | Take =>
      refine ⟨memory, by simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did],
        good, fun place => ?_, fun _ => rfl⟩
      split
      · rename_i same; rw [same, empty]; rfl
      · rfl
    | Put value =>
      refine ⟨memory ++ [(scope, [(key, value)])], by
        simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did, no_entries,
          entries], good.added has (by simp) (by simp), fun place => ?_, by simp [did]⟩
      obtain ⟨s, k⟩ := place
      simp only [holds, at_name_add _ has]
      by_cases same : s = scope
      · subst same
        by_cases same' : k = key
        · simp [same', at_name, left]
        · simp [same', at_name, Ne.symm same', has]
      · simp [same]
  | some inside =>
    have here : holds memory (scope, key) = at_name inside key := by simp [holds, has]
    have entry := at_name_entry has
    have some_ := good.holds _ entry
    have once := good.keys _ entry
    have there : at_name memory scope ≠ none := by simp [has]
    have back : with_name memory scope inside = memory := by
      have : ∀ e ∈ memory, (if e.1 = scope then (scope, inside) else e) = e := by
        intro e mem
        split
        · rename_i same
          have := at_name_of good.scopes (which := e.1) (value := e.2) mem
          rw [same, has] at this
          exact Prod.ext same.symm (Option.some.inj this)
        · rfl
      exact (List.map_congr_left this).trans (List.map_id _)
    rw [here] at ends ⊢
    have stays : ∀ place, holds memory place =
        if place = (scope, key) then at_name inside key else holds memory place := by
      intro place; split
      · rename_i same; rw [same, here]
      · rfl
    cases at_key : at_name inside key with
    | none =>
      rw [at_key] at ends stays
      cases next with
      | Keep =>
        exact ⟨memory, by simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends,
          did, entries, at_key, back], good, stays, fun _ => rfl⟩
      | Take =>
        exact ⟨memory, by simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends,
          did, entries, at_key, back], good, stays, fun _ => rfl⟩
      | Put value =>
        refine ⟨with_name memory scope (inside ++ [(key, value)]), by
          simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did, entries,
            at_key], good.changed (by simp) ?_, fun place => ?_, by simp [did]⟩
        · rw [List.map_append, List.nodup_append]
          refine ⟨once, by simp, fun a mem b last => ?_⟩
          obtain rfl : b = key := by simpa using last
          rintro rfl; exact at_name_none.1 at_key mem
        · obtain ⟨s, k⟩ := place
          simp only [holds, at_name_with _ there]
          by_cases same : s = scope
          · subst same
            by_cases same' : k = key
            · simp [same', at_name_add _ at_key, left]
            · simp [same', at_name_add _ at_key, has]
          · simp [same]
    | some value =>
      rw [at_key] at ends stays
      cases next with
      | Keep =>
        exact ⟨memory, by simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends,
          did, entries, at_key, back], good, stays, fun _ => rfl⟩
      | Put new =>
        refine ⟨with_name memory scope (with_name inside key new), by
          simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did, entries,
            at_key], good.changed (by simpa [with_name] using some_) (by rw [with_names]; exact once),
          fun place => ?_, by simp [did]⟩
        obtain ⟨s, k⟩ := place
        simp only [holds, at_name_with _ there]
        by_cases same : s = scope
        · subst same
          have at_key' : at_name inside key ≠ none := by simp [at_key]
          by_cases same' : k = key
          · simp [same', at_name_with _ at_key', left]
          · simp [same', at_name_with _ at_key', has]
        · simp [same]
      | Take =>
        by_cases last : without_name inside key = []
        · refine ⟨without_name memory scope, by
            simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did, entries,
              at_key, last, without_with], good.closed scope, fun place => ?_, by simp [did]⟩
          obtain ⟨s, k⟩ := place
          simp only [holds, at_name_without]
          by_cases same : s = scope
          · subst same
            by_cases same' : k = key
            · simp [same', left]
            · have := at_name_without inside key k
              rw [last] at this
              simp [same', at_name] at this
              simp [same', has, ← this]
          · simp [same]
        · refine ⟨with_name memory scope (without_name inside key), by
            simp [state_decide.kept.step, state_decide.kept.done, scope_map, has, ends, did, entries,
              at_key, last], good.changed last (once.sublist (without_names _ _)), fun place => ?_,
            by simp [did]⟩
          obtain ⟨s, k⟩ := place
          simp only [holds, at_name_with _ there]
          by_cases same : s = scope
          · subst same
            by_cases same' : k = key
            · simp [same', at_name_without, left]
            · simp [same', at_name_without, has]
          · simp [same]

/-! ## Each question -/

theorem get_is {memory : Memory d} (scope key : d.Name) :
    state_decide.kept.get d.clone (entries d) (scope_map d) memory scope key =
      ok (holds memory (scope, key)) := by
  cases has : at_name memory scope with
  | none => simp [state_decide.kept.get, scope_map, holds, has]
  | some inside =>
    cases at_key : at_name inside key <;>
      simp [state_decide.kept.get, scope_map, entries, holds, has, at_key, Data.clone]

/-- The keys that a scope has are the ones of its map. -/
theorem keys_are {memory : Memory d} (good : Good memory) (scope : d.Name) :
    Data.AllKeys (holds memory) scope (((at_name memory scope).getD []).map Prod.fst) := by
  cases has : at_name memory scope with
  | none => exact ⟨by simp, by simp [holds, has]⟩
  | some inside =>
    refine ⟨good.keys _ (at_name_entry has), fun key => ?_⟩
    simp only [Option.getD_some, holds, has, Option.bind_some, ne_eq]
    exact at_name_mem.symm

/-- A scope is there when it holds something. -/
theorem scope_is {memory : Memory d} (good : Good memory) (scope : d.Name) :
    scope ∈ memory.map Prod.fst ↔ ∃ key, holds memory (scope, key) ≠ none := by
  rw [← at_name_mem]
  constructor
  · intro there
    obtain ⟨inside, has⟩ := Option.ne_none_iff_exists'.1 there
    cases held : inside with
    | nil => exact (good.holds _ (at_name_entry has) held).elim
    | cons entry rest => exact ⟨entry.1, by simp [holds, has, held, at_name]⟩
  · rintro ⟨key, held⟩ none
    simp [holds, none] at held

section code

variable (s : Stored) (memory : Memory s.data)

theorem code_update {change : Option s.data.Value → s.Result × Option s.data.Value}
    {scope key : s.data.Name} {done after}
    (ends : state_decide.kept.step (entries s.data) (no_entries s.data) (scope_map s.data)
      (step s.data.Value s.Result) memory scope key change = ok (done, after)) :
    kv.code s (.update (name! "state:Entry") (scope, key) change) memory =
      some (some (done.seen, s.stamp), after) := by
  show (ended (state_decide.kept.step (entries s.data) (no_entries s.data) (scope_map s.data)
    (step s.data.Value s.Result) memory scope key change)).map _ = _
  rw [ends, ended_ok]; rfl

theorem code_values {scope : s.data.Name} {found}
    (ends : state_decide.kept.values (no_values s.data) (all_values s.data)
      (scope_map s.data) memory scope = ok found) :
    kv.code s (.scan (name! "state:Entry") (.values scope)) memory = some (some found, memory) := by
  show (ended (state_decide.kept.values (no_values s.data) (all_values s.data)
      (scope_map s.data) memory scope)).map _ = _
  rw [ends, ended_ok]; rfl

theorem step_keep {change : Option s.data.Value → s.Result × Option s.data.Value} {was seen}
    (is : change was = (seen, none)) :
    (step s.data.Value s.Result).next change was = ok (.Keep, seen) := by simp only [step, is]

theorem step_put {change : Option s.data.Value → s.Result × Option s.data.Value} {was seen value}
    (is : change was = (seen, some value)) :
    (step s.data.Value s.Result).next change was = ok (.Put value, seen) := by simp only [step, is]

/-- The values of a scope, the oldest key first. -/
theorem values_are {memory : Memory s.data} (good : Good memory) (scope : s.data.Name) :
    ∃ found, state_decide.kept.values (no_values s.data) (all_values s.data)
        (scope_map s.data) memory scope = ok found ∧
      found.map some = (((at_name memory scope).getD []).map Prod.fst).map
        fun key => holds memory (scope, key) := by
  cases has : at_name memory scope with
  | none => exact ⟨[], by simp [state_decide.kept.values, scope_map, no_values, has], rfl⟩
  | some inside =>
    refine ⟨inside.map Prod.snd, by simp [state_decide.kept.values, scope_map, all_values, has], ?_⟩
    simp only [Option.getD_some, List.map_map]
    refine List.map_congr_left fun entry mem => ?_
    simp only [Function.comp, holds, has, Option.bind_some]
    exact (at_name_of (good.keys _ (at_name_entry has)) mem).symm

theorem names_are {memory : Memory s.data} (good : Good memory) :
    Data.Query.Finds .names (holds memory) (s.data.shuffle (memory.map Prod.fst)) := by
  have same := s.data.shuffled (memory.map Prod.fst)
  exact ⟨same.nodup_iff.2 good.scopes, fun scope => by rw [same.mem_iff]; exact scope_is good scope⟩

/-- A scope and how many keys it has. -/
def sized (entry : s.data.Name × Scope s.data) : s.data.Name × Nat := (entry.1, entry.2.length)

theorem sizes_are {memory : Memory s.data} (good : Good memory) :
    Data.Query.Finds .sizes (holds memory) (s.data.shuffle (memory.map (sized s))) := by
  have same := s.data.shuffled (memory.map (sized s))
  constructor
  · refine ((same.map Prod.fst).nodup_iff).2 ?_
    rw [List.map_map]; exact good.scopes
  · intro scope size
    rw [same.mem_iff, List.mem_map]
    constructor
    · rintro ⟨entry, there, is⟩
      have keys := keys_are good entry.1
      rw [at_name_of good.scopes (value := entry.2) there] at keys
      obtain ⟨rfl, rfl⟩ := Prod.mk.inj is
      exact ⟨_, keys, by simpa using good.holds _ there, List.length_map _⟩
    · rintro ⟨keys, all, some_, length⟩
      obtain ⟨key, mem⟩ := List.exists_mem_of_ne_nil _ some_
      have there := (scope_is good scope).2 ⟨key, (all.2 key).1 mem⟩
      obtain ⟨⟨scope, inside⟩, inn, rfl⟩ := List.mem_map.1 there
      have mine := keys_are good scope
      rw [at_name_of good.scopes inn] at mine
      have same : keys.Perm (inside.map Prod.fst) :=
        same_ones _ _ all.1 mine.1 fun key => (all.2 key).trans (mine.2 key).symm
      refine ⟨_, inn, Prod.ext rfl ?_⟩
      exact (List.length_map _).symm.trans (same.length_eq.symm.trans length)

end code

/-- **State's own store does what the proofs of its functions count on.** -/
theorem kv_keeps : Keeps kv := by
  refine ⟨⟨⟨some_data, Unit, none⟩, ⟨((), ())⟩, ⟨()⟩⟩, fun s => ?_⟩
  refine ⟨Good, holds, Good.start, fun _ => rfl, fun question memory about good => ?_⟩
  cases question with
  | call => simp [Ask.about] at about
  | read entity place =>
    obtain rfl : entity = name! "state:Entry" := Option.some.inj about
    obtain ⟨scope, key⟩ := place
    refine ⟨some (holds memory (scope, key)), memory, ?_, good, fun told => .of_read⟩
    exact (congrArg (fun got => (ended got).map fun held => (some held, memory))
      (get_is (memory := memory) scope key)).trans (by rw [ended_ok]; rfl)
  | delete entity place =>
    obtain rfl : entity = name! "state:Entry" := Option.some.inj about
    obtain ⟨scope, key⟩ := place
    obtain ⟨after, ends, fine, then_, -⟩ := step_is
      (state_decide.Take.Insts.State_decideKeptStepVTuple s.data.Value) () good scope key
      (next := (.Take, ())) rfl
    refine ⟨some (holds memory (scope, key), s.stamp), after, ?_, fine, fun told =>
      .of_delete _ then_⟩
    exact (congrArg (fun got => (ended got).map fun (done, memory) => (some (done.old, s.stamp), memory))
      ends).trans (by rw [ended_ok])
  | update entity place change =>
    obtain rfl : entity = name! "state:Entry" := Option.some.inj about
    obtain ⟨scope, key⟩ := place
    cases is : change (holds memory (scope, key)) with
    | mk seen new =>
      -- Both kinds of an answer go the same way.
      have does : ∀ next, (step s.data.Value s.Result).next change (holds memory (scope, key)) =
            ok (next, seen) → next ≠ .Take →
            (∀ was, left was next = new.or was) →
          ∃ answer after, kv.code s (.update (name! "state:Entry") (scope, key) change) memory =
            some (answer, after) ∧ Good after ∧ ∀ told, Answers (k := s.data.kinds s.Result) steady
              (.update (name! "state:Entry") (scope, key) change)
              (Iii.entries (name! "state:Entry") (holds memory) told)
              (Iii.entries (name! "state:Entry") (holds after) told) answer := by
        intro next steps _ leaves
        obtain ⟨after, ends, fine, then_, -⟩ := step_is _ change good scope key steps
        refine ⟨some (seen, s.stamp), after, ?_, fine, fun told => .of_update _ is fun place =>
          (then_ place).trans (by rw [leaves]; rfl)⟩
        exact (code_update s memory ends).trans (by cases next <;> rfl)
      cases new with
      | none => exact does .Keep (step_keep s is) (by simp) fun _ => rfl
      | some value => exact does (.Put value) (step_put s is) (by simp) fun _ => rfl
  | scan entity query =>
    obtain rfl : entity = name! "state:Entry" := Option.some.inj about
    have found : ∀ {result : query.Found}, query.Finds (holds memory) result →
        kv.code s (.scan (name! "state:Entry") query) memory = some (some result, memory) →
        ∃ answer after, kv.code s (.scan (name! "state:Entry") query) memory = some (answer, after) ∧
          Good after ∧ ∀ told, Answers (k := s.data.kinds s.Result) steady
            (.scan (name! "state:Entry") query)
            (Iii.entries (name! "state:Entry") (holds memory) told)
            (Iii.entries (name! "state:Entry") (holds after) told) answer :=
      fun finds is => ⟨_, memory, is, good, fun _ => .of_scan finds⟩
    cases query with
    | values scope =>
      obtain ⟨_, ends, are⟩ := values_are s good scope
      exact found ⟨_, keys_are good scope, are⟩ (code_values s memory ends)
    | keys scope => exact found (keys_are good scope) rfl
    | names => exact found (names_are s good) rfl
    | sizes => exact found (sizes_are s good) rfl

end State
