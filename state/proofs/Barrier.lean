import Names

/-!
# A barrier says it once

About `../src/decide/barrier.rs`. Each arrival is one step of the store, so the arrivals of a barrier are
one after the other, whoever sends them.

- `one_all`: whatever arrives, and whatever each arrival expects, `All` is said once at most.
- `all_when_the_last_arrives`: it is said to the arrival that completes the barrier, and to no other.
  So when all that it waits for have arrived, exactly one was told.
-/

open Aeneas Aeneas.Std Result

namespace State

open state_decide.barrier

instance : DecidableEq Said := fun a b => by
  cases a <;> cases b <;> first | exact isTrue rfl | exact isFalse nofun

variable {S K C X : Type} [DecidableEq K]

/-- What the methods of `Arrivals` do: `there` are the keys that arrived, each one once. -/
structure Remembers (arrivals : Arrivals S K C) (there : S → Finset K) (complete : S → Bool) :
    Prop where
  is_complete : ∀ s, arrivals.is_complete s = ok (complete s)
  set_complete : ∀ s, ∃ after, arrivals.set_complete s = ok after ∧ complete after = true
  add : ∀ s key carried, ∃ new after, arrivals.add s key carried = ok (new, after) ∧
    complete after = complete s ∧ there after = insert key (there s)
  count : ∀ s, ∃ n : Usize, arrivals.count s = ok n ∧ n.val = (there s).card

/-- What the methods of `Expects` do. -/
structure Awaits (expects : Expects X K) (accepts : X → K → Bool) (total : X → Usize) : Prop where
  accepts : ∀ x key, expects.accepts x key = ok (accepts x key)
  total : ∀ x, expects.total x = ok (total x)

variable {arrivals : Arrivals S K C} {there : S → Finset K} {complete : S → Bool}
  {expects : Expects X K} {accepts : X → K → Bool} {total : X → Usize}

/-- One arrival, in full. -/
theorem arrives (remembers : Remembers arrivals there complete) (awaits : Awaits expects accepts total)
    (s : S) (x : X) (key : K) (carried : C) :
    ∃ said after, arrive arrivals expects s x key carried = ok (said, after) ∧
      (complete s = true → said ≠ .All ∧ after = s) ∧
      (complete s = false → accepts x key = false → said ≠ .All ∧ after = s) ∧
      (complete s = false → accepts x key = true →
        (said = .All ↔ (total x).val ≤ (insert key (there s)).card) ∧
        (complete after = true ↔ said = .All) ∧
        (said ≠ .All → there after = insert key (there s))) := by
  cases done : complete s with
  | true =>
    exact ⟨.Already, s, by simp [arrive, remembers.is_complete, done], by simp, nofun, nofun⟩
  | false => cases wanted : accepts x key with
    | false =>
      exact ⟨.Unexpected, s, by simp [arrive, remembers.is_complete, done, awaits.accepts, wanted],
        nofun, by simp, nofun⟩
    | true =>
      obtain ⟨new, s1, adds, same, now⟩ := remembers.add s key carried
      obtain ⟨n, counts, is⟩ := remembers.count s1
      obtain ⟨s2, sets, set_⟩ := remembers.set_complete s1
      rw [now] at is
      by_cases full : (total x).val ≤ (insert key (there s)).card
      · have full' : (total x).val ≤ n.val := is ▸ full
        exact ⟨.All, s2, by simp [arrive, remembers.is_complete, done, awaits.accepts, wanted, adds,
          counts, awaits.total, full', sets], nofun, nofun, fun _ _ =>
          ⟨by simp [full], by simp [set_], by simp⟩⟩
      · have full' : ¬ (total x).val ≤ n.val := is ▸ full
        have more : complete s1 = false := same.trans done
        cases new with
        | true =>
          exact ⟨.Waits, s1, by simp [arrive, remembers.is_complete, done, awaits.accepts, wanted, adds,
            counts, awaits.total, full'], nofun, nofun, fun _ _ =>
            ⟨by simp [full], by simp [more], fun _ => now⟩⟩
        | false =>
          exact ⟨.Again, s1, by simp [arrive, remembers.is_complete, done, awaits.accepts, wanted, adds,
            counts, awaits.total, full'], nofun, nofun, fun _ _ =>
            ⟨by simp [full], by simp [more], fun _ => now⟩⟩

/-- What each of these arrivals is told, one after the other. -/
def told (arrivals : Arrivals S K C) (expects : Expects X K) : S → List (X × K × C) → Result (List Said × S)
  | s, [] => ok ([], s)
  | s, (x, key, carried) :: rest => do
    let (said, after) ← arrive arrivals expects s x key carried
    let (others, last) ← told arrivals expects after rest
    ok (said :: others, last)

/-- **`All` is said once at most**, also when the arrivals do not agree on what they wait for. -/
theorem one_all (remembers : Remembers arrivals there complete) (awaits : Awaits expects accepts total) :
    ∀ (all : List (X × K × C)) (s : S), ∃ said after, told arrivals expects s all = ok (said, after) ∧
      said.count .All ≤ (if complete s then 0 else 1)
  | [], s => ⟨[], s, rfl, by simp⟩
  | (x, key, carried) :: rest, s => by
    obtain ⟨said, after, ends, already, other, one⟩ := arrives remembers awaits s x key carried
    obtain ⟨others, last, more, most⟩ := one_all remembers awaits rest after
    refine ⟨said :: others, last, by simp [told, ends, more], ?_⟩
    rw [List.count_cons]
    cases done : complete s with
    | true =>
      obtain ⟨no, same⟩ := already done
      subst same
      simp only [done, ite_true] at most ⊢
      simp [no]; simpa using most
    | false => cases wanted : accepts x key with
      | false =>
        obtain ⟨no, same⟩ := other done wanted
        subst same
        simp only [done] at most ⊢
        simp [no]; simpa using most
      | true =>
        obtain ⟨-, when_, -⟩ := one done wanted
        by_cases yes : said = .All
        · rw [when_.2 yes] at most
          simp only [ite_true, Nat.le_zero] at most
          simp [yes, most]
        · have : complete after = false := by
            cases h : complete after with
            | false => rfl
            | true => exact absurd (when_.1 h) yes
          rw [this] at most
          simp only [Bool.false_eq_true, ite_false] at most ⊢
          simp [yes, most]

/-- The keys among these that the barrier waits for. -/
def seen (accepts : X → K → Bool) (x : X) (keys : List (K × C)) : Finset K :=
  ((keys.map Prod.fst).filter (accepts x)).toFinset

theorem seen_more (x : X) (keys : List (K × C)) (key : K) (carried : C) :
    seen accepts x (keys ++ [(key, carried)]) =
      if accepts x key then insert key (seen accepts x keys) else seen accepts x keys := by
  ext one
  simp only [seen, List.map_append, List.filter_append, List.toFinset_append, Finset.mem_union,
    List.map_cons, List.map_nil]
  cases wanted : accepts x key <;> simp [wanted, or_comm]

/-- **The one that is told is the last one that it waited for.** After any arrivals at a barrier that
waits for `x`, the next one is told `All` exactly when those before it were not enough and it makes
them so. -/
theorem all_when_the_last_arrives (remembers : Remembers arrivals there complete)
    (awaits : Awaits expects accepts total) (x : X) (some_ : 0 < (total x).val) (s : S)
    (empty : there s = ∅) (new : complete s = false) :
    ∀ (keys : List (K × C)), ∃ said after,
      told arrivals expects s (keys.map fun (key, carried) => (x, key, carried)) = ok (said, after) ∧
      ∀ key carried, ∃ next last, arrive arrivals expects after x key carried = ok (next, last) ∧
        (next = .All ↔ (seen accepts x keys).card < (total x).val ∧
          (total x).val ≤ (seen accepts x (keys ++ [(key, carried)])).card) := by
  -- What the barrier remembers after these.
  have is : ∀ (keys : List (K × C)), ∃ said after,
      told arrivals expects s (keys.map fun (key, carried) => (x, key, carried)) = ok (said, after) ∧
      (complete after = true ↔ (total x).val ≤ (seen accepts x keys).card) ∧
      (complete after = false → there after = seen accepts x keys) := by
    intro keys
    induction keys using List.reverseRecOn with
    | nil =>
      refine ⟨[], s, rfl, ?_, fun _ => by simp [empty, seen]⟩
      rw [new]; simp [seen]; omega
    | append_singleton keys last ih =>
      obtain ⟨key, carried⟩ := last
      obtain ⟨said, after, ends, when_, holds⟩ := ih
      obtain ⟨next, after', arrives_, already, other, one⟩ := arrives remembers awaits after x key carried
      have both : ∀ (all : List (X × K × C)) (from_ : S) (said : List Said) (to_ : S),
          told arrivals expects from_ all = ok (said, to_) →
          told arrivals expects from_ (all ++ [(x, key, carried)]) = (do
            let (next, last) ← arrive arrivals expects to_ x key carried
            ok (said ++ [next], last)) := by
        intro all
        induction all with
        | nil =>
          intro from_ said to_ ends
          obtain ⟨rfl, rfl⟩ := Prod.mk.inj (Result.ok_injective ends)
          simp only [List.nil_append, told]
          obtain ⟨_, _, is_, -⟩ := arrives remembers awaits from_ x key carried
          simp [is_]
        | cons first rest more =>
          intro from_ said to_ ends
          obtain ⟨x', key', carried'⟩ := first
          obtain ⟨one, mid, first_, -⟩ := arrives remembers awaits from_ x' key' carried'
          obtain ⟨others, to', rest_, -⟩ := one_all remembers awaits rest mid
          simp only [told, first_, bind_ok, uncurry_apply_pair, rest_] at ends
          obtain ⟨rfl, rfl⟩ := Prod.mk.inj (Result.ok_injective ends)
          simp only [List.cons_append, told, first_, bind_ok, uncurry_apply_pair, more _ _ _ rest_]
          obtain ⟨_, _, is_, -⟩ := arrives remembers awaits to' x key carried
          simp [is_]
      refine ⟨said ++ [next], after', ?_, ?_⟩
      · rw [List.map_append]
        exact (both _ _ _ _ ends).trans (by simp [arrives_])
      · rw [seen_more]
        cases done : complete after with
        | true =>
          obtain ⟨-, same⟩ := already done
          subst same
          refine ⟨?_, fun no => by rw [done] at no; cases no⟩
          have enough := when_.1 done
          have : (total x).val ≤ (if accepts x key then insert key (seen accepts x keys)
              else seen accepts x keys).card := by
            split
            · exact enough.trans (Finset.card_le_card (Finset.subset_insert _ _))
            · exact enough
          simp [done, this]
        | false =>
          have held := holds done
          cases wanted : accepts x key with
          | false =>
            obtain ⟨-, same⟩ := other done wanted
            subst same
            simpa using ⟨when_, holds⟩
          | true =>
            obtain ⟨all, complete_, rest⟩ := one done wanted
            simp only [ite_true]
            rw [held] at all rest
            refine ⟨complete_.trans all, fun no => rest fun yes => ?_⟩
            rw [complete_.2 yes] at no; cases no
  intro keys
  obtain ⟨said, after, ends, when_, holds⟩ := is keys
  refine ⟨said, after, ends, fun key carried => ?_⟩
  obtain ⟨next, last, arrives_, already, other, one⟩ := arrives remembers awaits after x key carried
  refine ⟨next, last, arrives_, ?_⟩
  rw [seen_more]
  cases done : complete after with
  | true =>
    have enough := when_.1 done
    simp only [(already done).1, false_iff]
    omega
  | false =>
    have few : (seen accepts x keys).card < (total x).val := by
      by_contra h
      rw [when_.2 (by omega)] at done; cases done
    cases wanted : accepts x key with
    | false =>
      simp only [(other done wanted).1, false_iff, Bool.false_eq_true, ite_false]
      omega
    | true =>
      simp only [ite_true, few, true_and]
      rw [← holds done]; exact (one done wanted).1

end State
