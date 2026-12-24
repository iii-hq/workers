import Rust
import Kept
import Disk
import Barrier
import Edits

/-!
# All that is claimed of `state`

`iii.json` names the theorems that go to the engine: the `*_proven` of `Rust.lean`, and here that the
store under each function is proven too, when `state` keeps its entries itself and not in Redis.
-/

open Iii

namespace State

theorem set_stands : Stands set kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem update_stands : Stands update kv := ⟨kv_keeps, fun e => ⟨⟨e.data, _, none⟩, rfl⟩⟩
theorem compare_and_set_stands : Stands compare_and_set kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem delete_stands : Stands delete kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem get_stands : Stands get kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem list_stands : Stands list kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem list_keys_stands : Stands list_keys kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem list_groups_stands : Stands list_groups kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem scopes_stands : Stands scopes kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem scope_options_stands : Stands scope_options kv := ⟨kv_keeps, fun d => ⟨⟨d, _, none⟩, rfl⟩⟩
theorem barrier_stands : Stands barrier kv := ⟨kv_keeps, fun b => ⟨⟨b.data, _, none⟩, rfl⟩⟩

/-- For one of them, in full: a call of `state::set` on this store, from anything that the store can
hold, comes to its end without a panic. The entry has the value then, the reply says what it held
before, and one event says the same. -/
theorem set_on_store {d : Data} (request : SetRequest d) (order : Option Aeneas.Std.U64)
    (allowed : request.reserved request.place.1 = false) (small : request.too_large = false)
    {memory : Memory d} (good : Good memory)
    (told : List (Name × ((d.Name × d.Name) × state_decide.Event d.Value))) :
    ∃ after : Memory d, Good after ∧
      kv.runs (w := ⟨d, state_decide.kept.Done d.Value Unit, order⟩) () (setting request) memory told =
        some (.Ok ⟨holds memory request.place, request.value, ()⟩, after,
          (onChanged, request.place, stored (holds memory request.place) request.value order) :: told) ∧
      ∀ place, holds after place =
        if place = request.place then some request.value else holds memory place := by
  obtain ⟨⟨scope, key⟩, reserved, too_large, value⟩ := request
  let change := fun was : Option d.Value => did was (state_decide.kept.Next.Put value, ())
  obtain ⟨after, ends, fine, then_, -⟩ := step_is (step d.Value _) change good scope key
    (next := (.Put value, (change (holds memory (scope, key))).1)) rfl
  have code := code_update ⟨d, _, order⟩ memory ends
  refine ⟨after, fine, ?_, then_⟩
  simp only at allowed small
  simp only [setting, changing, allowed, small, Bool.false_eq_true, ite_false, Keeper.runs]
  exact (congrArg (Option.bind · _) code).trans rfl

end State
