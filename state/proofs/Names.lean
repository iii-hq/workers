import Aeneas
import StateDecide.Funs

/-!
# The lists of a reply

`listed`, in `../src/decide/names.rs`: only what the caller may see, all of it, each one as often as it
was, and in order. The worker sorts with Rust's library before it, and nothing here believes that:
`listed` looks at the order itself, and sorts when it is wrong.

No proof here counts with `usize`: that would make the check of each claim seconds longer.
-/

open Aeneas Aeneas.Std Result

namespace State

/-- A `Vec`. -/
def stack (T : Type) : state_decide.names.Stack (List T) T where
  none _ := ok []
  last list := ok (list.getLast?, list.dropLast)
  add list one := ok (list ++ [one])
  keep list most := ok (list.take most.val)

section
variable {T O P : Type}

theorem loop_done {α β : Type} {body : α → Result (ControlFlow α β)} {x : α} {y : β}
    (is : body x = ok (.done y)) : loop body x = ok y := by rw [loop, is]; simp

theorem loop_cont {α β : Type} {body : α → Result (ControlFlow α β)} {x x' : α}
    (is : body x = ok (.cont x')) : loop body x = loop body x' := by
  conv => lhs; rw [loop, is]
  simp

/-- What holds of the end of a program that `spec` is about. -/
theorem ends_so {T : Type} {result : Result T} {holds : T → Prop} (spec : WP.spec result holds) :
    ∃ value, result = ok value ∧ holds value := by
  cases result with
  | ret value => exact ⟨value, rfl, (WP.spec_ok value).1 spec⟩
  | vis e k => exact ((WP.spec_vis e k).1 spec).elim
  | div => exact (WP.spec_div.1 spec).elim

/-- A list is empty, or it has a last one. -/
theorem ends_with (list : List T) : list = [] ∨ ∃ rest one, list = rest ++ [one] := by
  rcases list.eq_nil_or_concat with none | ⟨rest, one, held⟩
  · exact .inl none
  · exact .inr ⟨rest, one, held.trans (List.concat_eq_append ..)⟩

theorem last_is : ∀ (rest : List T) (one : T),
    (rest ++ [one]).getLast? = some one ∧ (rest ++ [one]).dropLast = rest
  | [], _ => ⟨rfl, rfl⟩
  | [_], _ => ⟨rfl, rfl⟩
  | first :: second :: rest, one => by
    obtain ⟨last, others⟩ := last_is (second :: rest) one
    exact ⟨last, congrArg (first :: ·) others⟩

/-- Two lists that have the same ones, each one once, are the same but for the order. -/
theorem same_ones : ∀ (a b : List T), a.Nodup → b.Nodup → (∀ one, one ∈ a ↔ one ∈ b) → a.Perm b
  | [], b, _, _, same => by
    cases b with
    | nil => exact .refl _
    | cons one _ => exact nomatch (same one).2 (.head _)
  | one :: a, b, once_a, once_b, same => by
    obtain ⟨left, right, rfl⟩ := List.append_of_mem ((same one).1 (.head _))
    have middle : (left ++ one :: right).Perm (one :: (left ++ right)) := List.perm_middle
    have once_b := List.nodup_cons.1 (middle.nodup_iff.1 once_b)
    have once_a := List.nodup_cons.1 once_a
    refine .trans (.cons _ (same_ones a _ once_a.2 once_b.2 fun other => ?_)) middle.symm
    have same := (same other).trans middle.mem_iff
    constructor
    · intro there
      rcases List.mem_cons.1 (same.1 (.tail _ there)) with rfl | there'
      · exact absurd there once_a.1
      · exact there'
    · intro there
      rcases List.mem_cons.1 (same.2 (.tail _ there)) with rfl | there'
      · exact absurd there once_b.1
      · exact there'

theorem last_none : (stack T).last [] = ok (none, []) := rfl
theorem last_some (rest : List T) (one : T) : (stack T).last (rest ++ [one]) = ok (some one, rest) := by
  simp only [stack, last_is]

theorem none_is (like : List T) : (stack T).none like = ok [] := rfl
theorem add_is (list : List T) (one : T) : (stack T).add list one = ok (list ++ [one]) := rfl

/-! ## The merge -/

/-- Of any two, one comes first. A store that says the same twice does not give such a list: then the
reply has all of it still, in some order. So what is said of the order is said when this is `real`. -/
def Distinct (before : T → T → Bool) : List T → Prop :=
  List.Pairwise fun p q => before p q ≠ before q p

/-- `p` comes first, when the list goes `up`. -/
def Goes (real : Prop) (before : T → T → Bool) (up : Bool) (p q : T) : Prop :=
  real → (if up then before p q else before q p) = true

/-- What the order must do with the ones of a list: of any two, one comes first. -/
def Apart (real : Prop) (before : T → T → Bool) : List T → Prop :=
  List.Pairwise fun p q => real → before p q ≠ before q p

theorem Apart.perm {real : Prop} {before : T → T → Bool} {a b : List T} (apart : Apart real before a)
    (perm : a.Perm b) : Apart real before b :=
  (perm.pairwise_iff fun {_ _} h r => Ne.symm (h r)).1 apart

variable {real : Prop} {before : T → T → Bool}
  (links : ∀ p q r, before p q = true → before q r = true → before p r = true)

include links in
theorem Goes.chain {up : Bool} {p q r : T} (one : Goes real before up p q)
    (two : Goes real before up q r) : Goes real before up p r := by
  intro r
  cases up
  · exact links _ _ _ (two r) (one r)
  · exact links _ _ _ (one r) (two r)

variable (order : state_decide.names.Order O T) (o : O)
  (is : ∀ p q, order.before o p q = ok (before p q))

/-- Between two turns of the loop: `L` and `R` go the other way, and their last ones are taken. -/
def turn (L R both : List T) : Option T × List T × List T × List T × Option T :=
  (L.getLast?, L.dropLast, R.dropLast, both, R.getLast?)

include links is in
theorem merged_loop_is (up : Bool) : ∀ (n : Nat) (L R both : List T) (_ : L.length + R.length = n)
    (_ : Apart real before (L ++ R)) (_ : L.Pairwise fun p q => Goes real before up q p)
    (_ : R.Pairwise fun p q => Goes real before up q p) (_ : both.Pairwise (Goes real before up))
    (_ : ∀ p ∈ both, ∀ q ∈ L ++ R, Goes real before up p q),
    ∃ out, loop (fun (x, a, b, both, y) =>
        state_decide.names.merged_loop.body (stack T) order up o x a b both y) (turn L R both) = ok out ∧
      out.Perm (both ++ (L ++ R)) ∧ out.Pairwise (Goes real before up) := by
  intro n
  induction n with
  | zero =>
    intro L R both size _ _ _ sorted _
    obtain rfl : L = [] := List.length_eq_zero_iff.1 (Nat.eq_zero_of_add_eq_zero_right size)
    obtain rfl : R = [] := List.length_eq_zero_iff.1 (Nat.eq_zero_of_add_eq_zero_left size)
    exact ⟨both, loop_done (by simp [turn, state_decide.names.merged_loop.body]), by simp, sorted⟩
  | succ n ih =>
    intro L R both size apart left right sorted first
    -- One turn that takes the last one of `L`, or of `R`.
    have take : ∀ (L' R' : List T) (p : T) (perm : (L ++ R).Perm (p :: (L' ++ R')))
        (_ : L'.Pairwise fun p q => Goes real before up q p)
        (_ : R'.Pairwise fun p q => Goes real before up q p)
        (_ : ∀ q ∈ L' ++ R', Goes real before up p q)
        (step : state_decide.names.merged_loop.body (stack T) order up o (turn L R both).1
            (turn L R both).2.1 (turn L R both).2.2.1 both (turn L R both).2.2.2.2 =
            ok (.cont (turn L' R' (both ++ [p])))),
        ∃ out, loop (fun (x, a, b, both, y) =>
          state_decide.names.merged_loop.body (stack T) order up o x a b both y) (turn L R both) = ok out ∧
        out.Perm (both ++ (L ++ R)) ∧ out.Pairwise (Goes real before up) := by
      intro L' R' p perm left' right' least step
      have smaller : L'.length + R'.length = n := by
        have := perm.length_eq
        rw [List.length_append, size, List.length_cons, List.length_append] at this
        exact (Nat.succ.inj this).symm
      obtain ⟨out, ends, same, inorder⟩ := ih L' R' (both ++ [p]) smaller
        (List.pairwise_cons.1 (apart.perm perm)).2 left' right'
        (by
          rw [List.pairwise_append]
          refine ⟨sorted, List.pairwise_singleton _ _, fun q mem r last => ?_⟩
          obtain rfl : r = p := List.mem_singleton.1 last
          exact first q mem r (perm.mem_iff.2 (.head _)))
        (by
          intro q mem r rest
          rcases List.mem_append.1 mem with mem | mem
          · exact first q mem r (perm.mem_iff.2 (.tail _ rest))
          · obtain rfl : q = p := List.mem_singleton.1 mem
            exact least r rest)
      refine ⟨out, (loop_cont step).trans ends, same.trans ?_, inorder⟩
      rw [List.append_assoc]
      exact List.Perm.append_left _ perm.symm
    rcases ends_with L with rfl | ⟨L', p, rfl⟩
    · rcases ends_with R with rfl | ⟨R', q, rfl⟩
      · cases size
      · refine take [] R' q (by simp) .nil (List.pairwise_append.1 right).1 ?_ ?_
        · intro r mem
          exact (List.pairwise_append.1 right).2.2 r (by simpa using mem) q (by simp)
        · simp [turn, state_decide.names.merged_loop.body, stack, last_is, -List.getLast?_append]
    · have least : ∀ r ∈ L', Goes real before up p r := fun r mem =>
        (List.pairwise_append.1 left).2.2 r mem p (by simp)
      rcases ends_with R with rfl | ⟨R', q, rfl⟩
      · refine take L' [] p (by simp) (List.pairwise_append.1 left).1 .nil (by simpa using least) ?_
        simp [turn, state_decide.names.merged_loop.body, stack, last_is, -List.getLast?_append]
      · have least' : ∀ r ∈ R', Goes real before up q r := fun r mem =>
          (List.pairwise_append.1 right).2.2 r mem q (by simp)
        have one : real → before p q ≠ before q p :=
          (List.pairwise_append.1 apart).2.2 p (by simp) q (by simp)
        by_cases which : before p q = up
        · have goes : Goes real before up p q := by
            intro r; have one := one r; cases up <;> simp_all
          refine take L' (R' ++ [q]) p ?_ (List.pairwise_append.1 left).1 right ?_ ?_
          · exact List.perm_append_comm.append_right _
          · intro r mem
            rcases List.mem_append.1 mem with mem | mem
            · exact least r mem
            · rcases List.mem_append.1 mem with mem | mem
              · exact Goes.chain links goes (least' r mem)
              · obtain rfl : r = q := List.mem_singleton.1 mem
                exact goes
          · simp [turn, state_decide.names.merged_loop.body, stack, last_is, -List.getLast?_append, is, which]
        · have goes : Goes real before up q p := by
            intro r; have one := one r; cases up <;> simp_all
          refine take (L' ++ [p]) R' q ?_ left (List.pairwise_append.1 right).1 ?_ ?_
          · rw [← List.append_assoc]; exact List.perm_append_comm
          · intro r mem
            rcases List.mem_append.1 mem with mem | mem
            · rcases List.mem_append.1 mem with mem | mem
              · exact Goes.chain links goes (least r mem)
              · obtain rfl : r = p := List.mem_singleton.1 mem
                exact goes
            · exact least' r mem
          · simp [turn, state_decide.names.merged_loop.body, stack, last_is, -List.getLast?_append, is, which]

include links is in
theorem merged_is (up : Bool) (a b : List T) (apart : Apart real before (a ++ b))
    (left : a.Pairwise (Goes real before (!up))) (right : b.Pairwise (Goes real before (!up))) :
    ∃ out, state_decide.names.merged (stack T) order a b up o = ok out ∧
      out.Perm (a ++ b) ∧ out.Pairwise (Goes real before up) := by
  have flip : ∀ p q, Goes real before (!up) p q → Goes real before up q p := by
    intro p q h r; have h := h r; cases up <;> simpa using h
  obtain ⟨out, ends, same, sorted⟩ := merged_loop_is links order o is up _ a b [] rfl apart
    (left.imp (flip _ _)) (right.imp (flip _ _)) .nil (fun _ none => nomatch none)
  refine ⟨out, .trans ?_ ends, same, sorted⟩
  simp only [state_decide.names.merged, stack, bind_ok]; rfl

/-! ## The sort -/

/-- The two halves have all of the list, and none of them is empty. -/
theorem halves_are : ∀ (n : Nat) (list a b : List T) (_ : list.length = n) (_ : a ≠ []) (_ : b ≠ []),
    ∃ a' b', state_decide.names.sorted_loop (stack T) list a b = ok (a', b') ∧
      (list ++ (a ++ b)).Perm (a' ++ b') ∧ a' ≠ [] ∧ b' ≠ [] := by
  intro n
  induction n with
  | zero =>
    intro list a b size some_a some_b
    obtain rfl : list = [] := List.length_eq_zero_iff.1 size
    exact ⟨a, b, loop_done (by simp [state_decide.names.sorted_loop.body, stack]), .refl _, some_a, some_b⟩
  | succ n ih =>
    intro list a b size some_a some_b
    rcases ends_with list with rfl | ⟨rest, one, rfl⟩
    · cases size
    · obtain ⟨a', b', ends, same, some_a', some_b'⟩ := ih rest b (a ++ [one])
        (Nat.succ.inj ((List.length_append.symm.trans size : _ + 1 = _))) some_b
        (List.append_ne_nil_of_right_ne_nil _ (List.cons_ne_nil _ _))
      refine ⟨a', b', (loop_cont ?_).trans ends, .trans ?_ same, some_a', some_b'⟩
      · simp [state_decide.names.sorted_loop.body, last_some, add_is]
      · rw [List.append_assoc]
        refine List.Perm.append_left _ ?_
        rw [← List.append_assoc b a [one]]
        exact List.perm_append_comm.trans (List.Perm.append_right _ List.perm_append_comm)

theorem shorter {a b list : List T} (same : list.Perm (a ++ b)) (some_a : a ≠ []) (some_b : b ≠ []) :
    a.length < list.length ∧ b.length < list.length := by
  rw [same.length_eq, List.length_append]
  exact ⟨Nat.lt_add_of_pos_right (List.length_pos_iff.2 some_b),
    Nat.lt_add_of_pos_left (List.length_pos_iff.2 some_a)⟩

include links is in
theorem sorted_is : ∀ (n : Nat) (list : List T) (up : Bool), list.length = n →
    Apart real before list →
    ∃ out, state_decide.names.sorted (stack T) order list up o = ok out ∧
      out.Perm list ∧ out.Pairwise (Goes real before up) := by
  intro n
  induction n using Nat.strong_induction_on with
  | _ n ih =>
    intro list up size apart
    rw [state_decide.names.sorted]
    rcases ends_with list with rfl | ⟨rest, one, rfl⟩
    · exact ⟨[], by simp [last_none], .refl _, .nil⟩
    rcases ends_with rest with rfl | ⟨rest, two, rfl⟩
    · exact ⟨[one], by simp [stack], .refl _, List.pairwise_singleton _ _⟩
    obtain ⟨a, b, splits, same, some_a, some_b⟩ := halves_are _ rest [one] [two] rfl
      (List.cons_ne_nil _ _) (List.cons_ne_nil _ _)
    have same : (rest ++ [two] ++ [one]).Perm (a ++ b) := by
      refine .trans ?_ same
      rw [List.append_assoc]
      exact List.Perm.append_left _ List.perm_append_comm
    have small := shorter same some_a some_b
    have parts := List.pairwise_append.1 (apart.perm same)
    obtain ⟨a', a_is, a_same, a_sorted⟩ := ih _ (size ▸ small.1) a (!up) rfl parts.1
    obtain ⟨b', b_is, b_same, b_sorted⟩ := ih _ (size ▸ small.2) b (!up) rfl parts.2.1
    have both : (a' ++ b').Perm (rest ++ [two] ++ [one]) := (a_same.append b_same).trans same.symm
    obtain ⟨out, merges, out_same, out_sorted⟩ := merged_is links order o is up a' b'
      (apart.perm both.symm) a_sorted b_sorted
    refine ⟨out, ?_, out_same.trans both, out_sorted⟩
    have other : decide (¬ up = true) = !up := by cases up <;> rfl
    simp only [last_some, bind_ok, uncurry_apply_pair, none_is, add_is, List.nil_append, splits, other,
      a_is, b_is, merges]

/-! ## What is left out -/

/-- What `follows` says. -/
def next_goes (before : T → T → Bool) (newest : Option T) (one : T) (sorted : Bool) : Bool :=
  match newest with
  | some held => sorted && before held one
  | none => sorted

include is in
theorem follows_is (newest : Option T) (one : T) (sorted : Bool) :
    state_decide.names.follows order newest one sorted o = ok (next_goes before newest one sorted) := by
  cases newest <;> cases sorted <;> simp [state_decide.names.follows, next_goes, is]

theorem put_is (list : List T) (one : Option T) :
    state_decide.names.put (stack T) list one = ok (list ++ one.toList) := by
  cases one <;> simp [state_decide.names.put, add_is]

include links is in
theorem listed_loop_is (private_ : state_decide.names.Private P T) (p : P) (reserved : T → Bool)
    (hides : ∀ one, private_.is_reserved p one = ok (reserved one)) :
    ∀ (n : Nat) (all seen : List T) (newest : Option T) (up : Bool), all.length = n →
    (newest = none → seen = []) →
    (up = true → (seen ++ newest.toList).Pairwise fun p q => before p q = true) →
    ∃ seen' newest' up', state_decide.names.listed_loop (stack T) private_ order all p o seen newest up =
        ok (seen', newest', up') ∧
      (seen' ++ newest'.toList).Perm (seen ++ newest.toList ++ all.filter fun one => !reserved one) ∧
      (up' = true → (seen' ++ newest'.toList).Pairwise fun p q => before p q = true) := by
  intro n
  induction n with
  | zero =>
    intro all seen newest up size starts sorted
    obtain rfl : all = [] := List.length_eq_zero_iff.1 size
    exact ⟨seen, newest, up, loop_done (by simp [state_decide.names.listed_loop.body, stack]), by simp,
      sorted⟩
  | succ n ih =>
    intro all seen newest up size starts sorted
    rcases ends_with all with rfl | ⟨rest, one, rfl⟩
    · cases size
    have smaller : rest.length = n := Nat.succ.inj (List.length_append.symm.trans size : _ + 1 = _)
    cases hidden : reserved one with
    | true =>
      obtain ⟨seen', newest', up', ends, same, sorted'⟩ := ih rest seen newest up smaller starts sorted
      refine ⟨seen', newest', up', (loop_cont ?_).trans ends, ?_, sorted'⟩
      · simp [state_decide.names.listed_loop.body, last_some, hides, hidden]
      · simpa [hidden, List.filter_append] using same
    | false =>
      obtain ⟨seen', newest', up', ends, same, sorted'⟩ := ih rest (seen ++ newest.toList) (some one)
        (next_goes before newest one up) smaller nofun (by
          intro goes
          cases newest with
          | none => simp [starts rfl]
          | some held =>
            obtain ⟨was, goes⟩ : up = true ∧ before held one = true := by simpa [next_goes] using goes
            have sorted := sorted was
            refine List.pairwise_append.2 ⟨sorted, List.pairwise_singleton _ _, fun q mem r last => ?_⟩
            obtain rfl : r = one := List.mem_singleton.1 last
            rcases List.mem_append.1 mem with mem | mem
            · exact links _ _ _ ((List.pairwise_append.1 sorted).2.2 q mem held (.head _)) goes
            · obtain rfl : q = held := List.mem_singleton.1 mem
              exact goes)
      refine ⟨seen', newest', up', (loop_cont ?_).trans ends, ?_, sorted'⟩
      · simp [state_decide.names.listed_loop.body, last_some, hides, hidden, follows_is order o is, put_is]
      · rw [List.append_assoc] at same
        refine same.trans (List.Perm.append_left _ ?_)
        simpa [hidden, List.filter_append] using
          (List.perm_append_comm (l₁ := [one]) (l₂ := rest.filter fun one => !reserved one))

include links is in
/-- **The list of a reply**: the ones that are not reserved, each as often as it was, in order. -/
theorem listed_is (private_ : state_decide.names.Private P T) (p : P) (reserved : T → Bool)
    (hides : ∀ one, private_.is_reserved p one = ok (reserved one)) (all : List T) :
    ∃ out, state_decide.names.listed (stack T) private_ order all p o = ok out ∧
      out.Perm (all.filter fun one => !reserved one) ∧
      (Distinct before all → out.Pairwise fun p q => before p q = true) := by
  have apart : Apart (Distinct before all) before all := by
    by_cases real : Distinct before all
    · exact List.Pairwise.imp (fun h _ => h) real
    · exact List.pairwise_of_forall fun _ _ r => absurd r real
  obtain ⟨seen, newest, up, ends, same, goes⟩ :=
    listed_loop_is links order o is private_ p reserved hides _ all [] none true rfl (fun _ => rfl) fun _ => .nil
  cases up with
  | true =>
    refine ⟨seen ++ newest.toList, ?_, same, fun _ => goes rfl⟩
    simp [state_decide.names.listed, none_is, ends, put_is]
  | false =>
    obtain ⟨out, sorts, out_same, sorted⟩ := sorted_is links order o is _ (seen ++ newest.toList) true rfl
      (Apart.perm (List.Pairwise.sublist List.filter_sublist apart) same.symm)
    refine ⟨out, ?_, out_same.trans same, fun real => sorted.imp fun h => h real⟩
    simp [state_decide.names.listed, none_is, ends, put_is, sorts]

end

end State
