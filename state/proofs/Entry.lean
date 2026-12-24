import Iii.Proven
import Iii.Kept
import Names

/-!
# What `state` registers, and what it stores with

`StateDecide` is `src/decide.rs` and `src/decide/` in Lean. This file says what the worker gives that
Rust when it asks. It proves nothing, and it is part of the program: whoever reads the worker reads
this too, beside `Place` in `src/functions.rs`, and the methods of `Scope` and of the map of the
scopes in `src/store.rs`. Each of those is one call of Rust's library, or of `indexmap`.
-/

open Aeneas Aeneas.Std Result

namespace State

/-- What the Rust is generic in: the proofs are for any of it. -/
structure Data where
  /-- The stored values: `is_null`, `==`, `null` and `clone` of a `serde_json::Value` end, and
  `clone` gives an equal value. -/
  Value : Type
  is_null : Value → Bool
  same : Value → Value → Bool
  null : Value
  /-- The names of scopes and keys: strings, in the order of their bytes. -/
  Name : Type
  same_name : DecidableEq Name
  before : Name → Name → Bool
  links : ∀ a b c, before a b = true → before b c = true → before a c = true
  apart : ∀ a b, a ≠ b → before a b ≠ before b a
  /-- The order in which a `HashMap` gives what it has: any. -/
  shuffle : {T : Type} → List T → List T
  shuffled : ∀ {T : Type} (list : List T), (shuffle list).Perm list

namespace Data

instance (d : Data) : DecidableEq d.Name := d.same_name

def held (d : Data) : state_decide.Held d.Value where
  is_null value := ok (d.is_null value)
  same a b := ok (d.same a b)
  null := ok d.null

def clone (d : Data) : core.clone.Clone d.Value where
  clone value := ok value

/-- What can be asked of many entries: the values and the keys of a scope, the scopes, and how many
keys each has. -/
inductive Query (d : Data) where
  | values (scope : d.Name)
  | keys (scope : d.Name)
  | names
  | sizes

@[reducible] def Query.Found {d : Data} : Query d → Type
  | .values _ => List d.Value
  | .keys _ => List d.Name
  | .names => List d.Name
  | .sizes => List (d.Name × Nat)

/-- `keys` are all the keys of `scope`, each one once. -/
def AllKeys {d : Data} (held : d.Name × d.Name → Option d.Value) (scope : d.Name)
    (keys : List d.Name) : Prop :=
  keys.Nodup ∧ ∀ key, key ∈ keys ↔ held (scope, key) ≠ none

/-- What each query must find. -/
def Query.Finds {d : Data} : (query : Query d) → (d.Name × d.Name → Option d.Value) →
    query.Found → Prop
  | .values scope, held, found => ∃ keys, AllKeys held scope keys ∧
      found.map some = keys.map fun key => held (scope, key)
  | .keys scope, held, found => AllKeys held scope found
  | .names, held, found => found.Nodup ∧
      ∀ scope, scope ∈ found ↔ ∃ key, held (scope, key) ≠ none
  | .sizes, held, found => (found.map Prod.fst).Nodup ∧
      ∀ scope size, (scope, size) ∈ found ↔
        ∃ keys, AllKeys held scope keys ∧ keys ≠ [] ∧ keys.length = size

/-- What the handlers work with. `Result` is what one wants back from its step. A scope and a key
are where an entry is. -/
@[reducible] def kinds (d : Data) (Result : Type) : Iii.Kinds where
  Place := d.Name × d.Name
  same := inferInstance
  Value := d.Value
  Result := Result
  Query := Query d
  Found := Query.Found
  Finds := Query.Finds
  Stamp := Option U64
  Message := (d.Name × d.Name) × state_decide.Event d.Value
  Heard := Unit

end Data

open Data

/-! ## What the worker gives a handler -/

/-- What the Rust gives, when it comes to its end without a panic. -/
noncomputable def ended {Reply : Type} (rust : Result Reply) : Option Reply :=
  match rust.match with
  | .ok reply => some reply
  | .vis _ _ => none
  | .div => none

/-- An answer of the store, for the Rust. A store that gives none has failed, and the Rust hears
that. -/
def heard {Answer Memory : Type} : Option Answer × Memory →
    Result (core.result.Result Answer Unit × Memory)
  | (some answer, memory) => ok (.Ok answer, memory)
  | (none, memory) => ok (.Err (), memory)

abbrev Refusable (Answer : Type) := core.result.Result Answer (state_decide.Refused Unit)

/-- What `kept::step` says of a step that did this to an entry. -/
def did {V A : Type} (was : Option V) : state_decide.kept.Next V × A →
    state_decide.kept.Done V A × Option V
  | (.Keep, seen) => (⟨none, seen, false, false, none⟩, none)
  | (.Put value, seen) => (⟨was, seen, true, true, none⟩, some value)
  | (.Take, seen) => (⟨was, seen, true, was.isSome, none⟩, none)

open Classical in
/-- What a step of the Rust is. If it can panic, or take the entry, then there is no such change. -/
noncomputable def change {S V A : Type} (rust : state_decide.kept.Step S V A) (step : S) :
    Option (Option V → state_decide.kept.Done V A × Option V) :=
  if ends : ∀ was, ∃ after, rust.next step was = ok after ∧ after.1 ≠ .Take then
    some fun was => did was (ends was).choose
  else none

/-- The store gives a step its place in the same moment. -/
def placed {V A : Type} (answer : state_decide.kept.Done V A × Option U64) :
    state_decide.kept.Done V A :=
  { answer.1 with order := if answer.1.stepped then answer.2 else none }

/-- `Place`, for a function that changes one entry. -/
noncomputable def changes {d : Data} {S A : Type} (rust : state_decide.kept.Step S d.Value A)
    (place : d.Name × d.Name) {Memory : Type}
    (provider : Iii.Provider (Iii.asks (d.kinds (state_decide.kept.Done d.Value A))) Memory) :
    state_decide.Changes Memory d.Value A S Unit where
  keptStepInst := rust
  change memory step :=
    match change rust step with
    | none => fail .panic
    | some step => heard ((fun (answer, memory) => (answer.map placed, memory))
        (provider (.update (name! "state:Entry") place step) memory))
  tell memory event := ok (provider (.call (name! "state::on-changed") (place, event)) memory).2

/-- A scope of a private namespace is reserved: no public function reads, writes or names it. -/
abbrev Reserved (d : Data) := d.Name → Bool

/-! ## The handlers -/

structure SetRequest (d : Data) where
  place : d.Name × d.Name
  reserved : Reserved d
  /-- The value has more bytes than `max_value_bytes`. -/
  too_large : Bool
  value : d.Value

/-- `state::set`. -/
noncomputable def set : Iii.Handler where
  id := name! "state::set"
  Setting := Data
  kinds d := d.kinds (state_decide.kept.Done d.Value Unit)
  Request := SetRequest
  Reply d := Refusable (state_decide.Changed d.Value Unit)
  code d request _ provider memory :=
    ended (state_decide.set d.clone
      (changes (state_decide.Put.Insts.State_decideKeptStepVTuple d.Value) request.place provider)
      memory (request.reserved request.place.1) request.too_large request.value)

/-- The values, and the operations of an update: any that give a value and end. -/
structure Edits where
  data : Data
  /-- What the operations could not do. -/
  Notes : Type
  Edit : Type
  apply : Edit → Option data.Value → data.Value × Notes

def Edits.edit (e : Edits) : state_decide.Edit e.Edit e.data.Value e.Notes where
  apply edit was := ok (e.apply edit was)

structure UpdateRequest (e : Edits) where
  place : e.data.Name × e.data.Name
  reserved : Reserved e.data
  edit : e.Edit

/-- `state::update`. -/
noncomputable def update : Iii.Handler where
  id := name! "state::update"
  Setting := Edits
  kinds e := e.data.kinds (state_decide.kept.Done e.data.Value (e.data.Value × e.Notes))
  Request := UpdateRequest
  Reply e := Refusable (state_decide.Changed e.data.Value e.Notes)
  code e request _ provider memory :=
    ended (state_decide.update e.data.clone e.edit
      (changes (state_decide.Edited.Insts.State_decideKeptStepVPair e.data.clone e.edit)
        request.place provider)
      memory (request.reserved request.place.1) request.edit)

structure SwapRequest (d : Data) where
  place : d.Name × d.Name
  reserved : Reserved d
  swap : state_decide.Swap d.Value

/-- `state::compare-and-set`. -/
noncomputable def compare_and_set : Iii.Handler where
  id := name! "state::compare-and-set"
  Setting := Data
  kinds d := d.kinds (state_decide.kept.Done d.Value (Option d.Value))
  Request := SwapRequest
  Reply d := Refusable (state_decide.Swapped d.Value)
  code d request _ provider memory :=
    ended (state_decide.compare_and_set d.held d.clone
      (changes (state_decide.Shared0Swap.Insts.State_decideKeptStepVOption d.held d.clone)
        request.place provider)
      memory (request.reserved request.place.1) request.swap)

structure OneRequest (d : Data) where
  place : d.Name × d.Name
  reserved : Reserved d

/-- `state::delete`. -/
noncomputable def delete : Iii.Handler where
  id := name! "state::delete"
  Setting := Data
  kinds d := d.kinds Unit
  Request := OneRequest
  Reply d := Refusable (Option d.Value)
  code d request _ provider memory :=
    ended (state_decide.delete
      { look := fun memory => heard (provider (.read (name! "state:Entry") request.place) memory)
        remove_entry := fun memory => heard
          ((fun (answer, memory) => (answer.map fun (old, order) =>
              ({ old, seen := (), stepped := true, changed := old.isSome, order } :
                state_decide.kept.Done d.Value Unit), memory))
            (provider (.delete (name! "state:Entry") request.place) memory))
        tell := fun memory event =>
          ok (provider (.call (name! "state::on-changed") (request.place, event)) memory).2 }
      memory (request.reserved request.place.1))

/-- `state::get`. -/
noncomputable def get : Iii.Handler where
  id := name! "state::get"
  Setting := Data
  kinds d := d.kinds Unit
  Request := OneRequest
  Reply d := Refusable (Option d.Value)
  code _ request _ provider memory :=
    ended (state_decide.ask
      { ask := fun memory => heard (provider (.read (name! "state:Entry") request.place) memory) }
      memory (request.reserved request.place.1))

structure ScopeRequest (d : Data) where
  scope : d.Name
  reserved : Reserved d

/-- `state::list`. -/
noncomputable def list : Iii.Handler where
  id := name! "state::list"
  Setting := Data
  kinds d := d.kinds Unit
  Request := ScopeRequest
  Reply d := Refusable (List d.Value)
  code _ request _ provider memory :=
    ended (state_decide.ask
      { ask := fun memory => heard
          (provider (.scan (name! "state:Entry") (.values request.scope)) memory) }
      memory (request.reserved request.scope))

/-- `state::list_keys`. -/
noncomputable def list_keys : Iii.Handler where
  id := name! "state::list_keys"
  Setting := Data
  kinds d := d.kinds Unit
  Request := ScopeRequest
  Reply d := Refusable (List d.Name)
  code _ request _ provider memory :=
    ended (state_decide.ask
      { ask := fun memory => heard
          (provider (.scan (name! "state:Entry") (.keys request.scope)) memory) }
      memory (request.reserved request.scope))

/-- `ByName`, and who may see what. -/
def by_name (d : Data) : state_decide.names.Order Unit d.Name where
  before _ a b := ok (d.before a b)

def hides (d : Data) : state_decide.names.Private (Reserved d) d.Name where
  is_reserved reserved scope := ok (reserved scope)

/-- The same of a scope and how many keys it has. -/
def by_scope (d : Data) : state_decide.names.Order Unit (d.Name × Nat) where
  before _ a b := ok (d.before a.1 b.1)

def hides_scope (d : Data) : state_decide.names.Private (Reserved d) (d.Name × Nat) where
  is_reserved reserved scope := ok (reserved scope.1)

def count (d : Data) : state_decide.names.Counted (d.Name × Nat) where
  than one other := ok (if one.2 = other.2 then .Same else if other.2 < one.2 then .More else .Fewer)

/-- `state::list_groups`. -/
noncomputable def list_groups : Iii.Handler where
  id := name! "state::list_groups"
  Setting := Data
  kinds d := d.kinds Unit
  Request := Reserved
  Reply d := Refusable (List d.Name)
  code d reserved _ provider memory :=
    ended (state_decide.list (stack _)
      { ask := fun memory => heard (provider (.scan (name! "state:Entry") .names) memory) }
      (hides d) (by_name d) memory reserved ())

/-- `state::scopes`. -/
noncomputable def scopes : Iii.Handler where
  id := name! "state::scopes"
  Setting := Data
  kinds d := d.kinds Unit
  Request := Reserved
  Reply d := Refusable (List (d.Name × Nat))
  code d reserved _ provider memory :=
    ended (state_decide.list (stack _)
      { ask := fun memory => heard (provider (.scan (name! "state:Entry") .sizes) memory) }
      (hides_scope d) (by_scope d) memory reserved ())

/-- `most` is `MAX_SCOPE_OPTIONS`. -/
structure OptionsRequest (d : Data) where
  reserved : Reserved d
  most : Usize

/-- `state::scope-options`. -/
noncomputable def scope_options : Iii.Handler where
  id := name! "state::scope-options"
  Setting := Data
  kinds d := d.kinds Unit
  Request := OptionsRequest
  Reply d := Refusable (List (d.Name × Nat))
  code d request _ provider memory :=
    ended (state_decide.list_first (stack _)
      { ask := fun memory => heard (provider (.scan (name! "state:Entry") .sizes) memory) }
      (hides_scope d)
      (state_decide.names.Most.Insts.State_decideNamesOrder (count d) (by_scope d)) memory
      request.reserved ⟨()⟩ request.most)

/-- One arrival: what it answers, and what it makes of the arrivals before it. -/
structure Arrivals where
  data : Data
  Decision : Type
  Arrival : Type
  arrive : Arrival → Option data.Value → Decision × Option data.Value

/-- `state::barrier`. Its scope is reserved, for everybody else. -/
noncomputable def barrier : Iii.Handler where
  id := name! "state::barrier"
  Setting := Arrivals
  kinds b := b.data.kinds b.Decision
  Request b := (b.data.Name × b.data.Name) × b.Arrival
  Reply b := Refusable (b.Decision × Option U64)
  code b request _ provider memory :=
    ended (state_decide.ask
      { ask := fun memory => heard
          (provider (.update (name! "state:Entry") request.1 (b.arrive request.2)) memory) }
      memory false)

/-- `state::on-changed`. It asks for nothing. -/
noncomputable def on_changed : Iii.Handler where
  id := name! "state::on-changed"
  Setting := Type
  kinds _ := ⟨Unit, inferInstance, Unit, Unit, Empty, nofun, nofun, Unit, Unit, Unit⟩
  Request Event := Event
  Reply Event := Event
  code _ event _ _ memory := (ended (state_decide.on_changed event)).map fun event => (event, memory)

/-! ## The store -/

/-- The entries of a scope, the oldest first: an `IndexMap`. -/
abbrev Scope (d : Data) := List (d.Name × d.Value)

/-- What the store has: a `HashMap` of its scopes. -/
abbrev Memory (d : Data) := List (d.Name × Scope d)

variable {d : Data}

/-- The value of a name in a map. -/
def at_name {V : Type} : List (d.Name × V) → d.Name → Option V
  | [], _ => none
  | (one, value) :: rest, which => if one = which then some value else at_name rest which

/-- The same map, with another value for a name that it has. -/
def with_name {V : Type} (map : List (d.Name × V)) (which : d.Name) (value : V) : List (d.Name × V) :=
  map.map fun entry => if entry.1 = which then (which, value) else entry

def without_name {V : Type} (map : List (d.Name × V)) (which : d.Name) : List (d.Name × V) :=
  map.filter fun entry => entry.1 ≠ which

/-- An `IndexMap`: where an entry is, is its key. -/
def entries (d : Data) : state_decide.kept.Entries (Scope d) d.Name d.Value d.Name where
  find map which := ok ((at_name map which).map fun _ => which)
  held map which := ok (at_name map which)
  replace map which value := ok (at_name map which, with_name map which value)
  add map which value := ok (map ++ [(which, value)])
  take map which := ok (at_name map which, without_name map which)
  is_empty map := ok map.isEmpty

def all_values (d : Data) : state_decide.kept.Values (Scope d) (List d.Value) where
  values map := ok (map.map Prod.snd)

def no_values (d : Data) : core.default.Default (List d.Value) where
  default := ok []

def no_entries (d : Data) : core.default.Default (Scope d) where
  default := ok []

/-- A `HashMap`. -/
def scope_map (d : Data) : state_decide.kept.Scopes (Memory d) d.Name (Scope d) where
  scope map which := ok (at_name map which)
  scope_mut map which := ok (at_name map which, fun
    | some scope => with_name map which scope
    | none => map)
  «open» map which scope := ok (map ++ [(which, scope)])
  close map which := ok (without_name map which)

/-- A step that is a function. -/
def step (V R : Type) : state_decide.kept.Step (Option V → R × Option V) V R where
  next step was := ok (match step was with
    | (seen, none) => (.Keep, seen)
    | (seen, some value) => (.Put value, seen))

/-- What a store works with, for whatever a handler wants back. -/
structure Stored where
  data : Data
  Result : Type
  /-- The place that a step gets. Nothing is said of it here. -/
  stamp : Option U64

/-- `KvStore`: each method, with the store locked. The names and the sizes are one call of the
`HashMap` each, and `list_keys` is one of the `IndexMap`. -/
noncomputable def kv : Iii.Keeper where
  entity := name! "state:Entry"
  Setting := Stored
  kinds s := s.data.kinds s.Result
  Memory s := Memory s.data
  start _ := []
  code s
    | .read _ (scope, key), memory => (ended (state_decide.kept.get s.data.clone (entries s.data)
        (scope_map s.data) memory scope key)).map fun held => (some held, memory)
    | .scan _ (.values scope), memory => (ended (state_decide.kept.values (no_values s.data)
        (all_values s.data) (scope_map s.data) memory scope)).map fun found => (some found, memory)
    | .scan _ (.keys scope), memory =>
        some (some (((at_name memory scope).getD []).map Prod.fst), memory)
    | .scan _ .names, memory => some (some (s.data.shuffle (memory.map Prod.fst)), memory)
    | .scan _ .sizes, memory => some (some (s.data.shuffle (memory.map fun (which, scope) =>
        (which, scope.length))), memory)
    | .update _ (scope, key) change, memory => (ended (state_decide.kept.step (entries s.data)
        (no_entries s.data) (scope_map s.data) (step _ _) memory scope key change)).map
        fun (done, memory) => (some (done.seen, s.stamp), memory)
    | .delete _ (scope, key), memory => (ended (state_decide.kept.step (entries s.data)
        (no_entries s.data) (scope_map s.data) (state_decide.Take.Insts.State_decideKeptStepVTuple _)
        memory scope key ())).map fun (done, memory) => (some (done.old, s.stamp), memory)
    | .call .., _ => none

end State
