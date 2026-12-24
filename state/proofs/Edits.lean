import Names

/-!
# What an update does to a value

About `../src/decide/edits.rs`, for any JSON value that does what `Values` says of `serde_json`.

- `at_place`: an operation leaves at its path what `made` says: the value of a `set`, the list or text
  with one more at its end, the exact sum, the object with the entries of the other, or nothing.
- `at_others`: whatever is not at that path, nor under it, nor on the way to it, is as it was.
- `refused_as_it_was`: an operation that was not done changed nothing.
- `sum_exact`: a sum is the exact one, or it is refused: it never wraps.
- `apply_ends`: no update panics, and its operations are done one after the other, the first one first.
-/

open Aeneas Aeneas.Std Result

namespace State.Edits

open state_decide.edits

instance : DecidableEq Shape := fun a b => by
  cases a <;> cases b <;> first | exact isTrue rfl | exact isFalse nofun

variable {K V : Type} [DecidableEq K]

/-- What the methods of `Json` do. `fields` are the entries of an object. -/
structure Values (json : Json V K) (kind : V → Shape) (fields : V → K → Option V) : Prop where
  null : ∃ v, json.null = ok v ∧ kind v = .Null
  object : ∃ v, json.object = ok v ∧ kind v = .Object ∧ ∀ k, fields v k = none
  shape : ∀ v, json.shape v = ok (kind v)
  /-- What is no object has no entries. -/
  none : ∀ v k, kind v ≠ .Object → fields v k = none
  take : ∀ v k, kind v = .Object → ∃ rest, json.take v k = ok (fields v k, rest) ∧
    kind rest = .Object ∧ (∀ o, o ≠ k → fields rest o = fields v o) ∧
    -- What was taken, put back in its place, or what was not there, removed.
    (∀ held, fields v k = some held → json.put rest k held = ok v) ∧
    (fields v k = Option.none → rest = v)
  put : ∀ v k new, kind v = .Object → ∃ after, json.put v k new = ok after ∧
    kind after = .Object ∧ ∀ o, fields after o = if o = k then some new else fields v o
  leave_out : ∀ v k, kind v = .Object → ∃ after, json.leave_out v k = ok after ∧
    kind after = .Object ∧ ∀ o, fields after o = if o = k then Option.none else fields v o
  put_all : ∀ v other, kind v = .Object → ∃ after, json.put_all v other = ok after ∧
    kind after = .Object ∧ ∀ o, fields after o = (fields other o).or (fields v o)
  push : ∀ v new, ∃ after, json.push v new = ok after
  push_text : ∀ v other, ∃ after, json.push_text v other = ok after
  list : ∀ v, ∃ after, json.list v = ok after
  integer : ∀ v, ∃ n, json.integer v = ok n ∧
    ∀ i, n = some i → -2 ^ 63 ≤ i.val ∧ i.val < 2 ^ 64
  of_integer : ∀ i, ∃ after, json.of_integer i = ok after
  float_sum : ∀ v i, ∃ sum, json.float_sum v i = ok sum

/-- A path: its keys. -/
def keys (K : Type) : Path (List K) K where
  first path := ok path.head?
  rest path := ok path.tail

/-! ## Sums -/

/-- What an operation adds: an `i64`, or the opposite of one. -/
def Small (i : I128) : Prop := -2 ^ 63 ≤ i.val ∧ i.val ≤ 2 ^ 63

theorem least_is : ∃ i : I128, LEAST = ok i ∧ i.val = -2 ^ 63 :=
  ⟨IScalar.cast .I128 core.num.I64.MIN, by unfold LEAST; rfl, by decide⟩
theorem most_is : ∃ i : I128, MOST = ok i ∧ i.val = 2 ^ 64 - 1 :=
  ⟨UScalar.hcast .I128 core.num.U64.MAX, by unfold MOST; rfl, by decide⟩

theorem sum_exact (value by_ : I128) (one : -2 ^ 63 ≤ value.val ∧ value.val < 2 ^ 64) (two : Small by_) :
    ∃ result, sum value by_ = ok result ∧
      match result with
      | some total => total.val = value.val + by_.val
      | none => value.val + by_.val < -2 ^ 63 ∨ 2 ^ 64 ≤ value.val + by_.val := by
  obtain ⟨total, adds, is⟩ := ends_so (I128.add_spec (x := value) (y := by_)
    (by have := two.1; scalar_tac) (by have := two.2; scalar_tac))
  obtain ⟨least, least_, small⟩ := least_is
  obtain ⟨most, most_, big⟩ := most_is
  unfold sum
  simp only [adds, bind_ok, least_, most_]
  by_cases a : total.val < least.val
  · exact ⟨none, by simp [a], .inl (by omega)⟩
  · by_cases b : total.val > most.val
    · exact ⟨none, by simp [a, b], .inr (by omega)⟩
    · exact ⟨some total, by simp [a, b], by simpa using is⟩

/-! ## One value -/

section
variable {json : Json V K} {kind : V → Shape} {fields : V → K → Option V}

/-- What is at `path`. -/
def look (fields : V → K → Option V) : Option V → List K → Option V
  | held, [] => held
  | held, key :: rest => look fields (held.bind (fields · key)) rest

omit [DecidableEq K] in
theorem look_none (path : List K) : look fields none path = none := by
  induction path with
  | nil => rfl
  | cons _ _ ih => exact ih

/-- `held` if it is an object, and else an empty one: with the same entries. -/
theorem object_of_is (values : Values json kind fields) (held : Option V) :
    ∃ outer, object_of json held = ok outer ∧ kind outer = .Object ∧
      (∀ k, fields outer k = held.bind (fields · k)) ∧
      ∀ v, held = some v → kind v = .Object → outer = v := by
  obtain ⟨empty, makes, is, no⟩ := values.object
  cases held with
  | none => exact ⟨empty, by simp [object_of, makes], is, fun k => by simp [no k], nofun⟩
  | some v =>
    by_cases object : kind v = .Object
    · refine ⟨v, by simp [object_of, values.shape, object], object, fun _ => rfl, ?_⟩
      intro w same _; exact Option.some.inj same
    · refine ⟨empty, ?_, is, fun k => by simp [no k, values.none v k object], ?_⟩
      · cases shape : kind v <;> simp_all [object_of, values.shape]
      · intro w same is_; cases same; exact absurd is_ object

/-- An addend is an `i64`, or the opposite of one: `Reader` in `../src/update_ops.rs` gives no other. -/
def Fits : Edit V → Prop
  | .Add by_ => Small by_
  | _ => True

/-- What an operation leaves of what was `held`. -/
def Made (json : Json V K) (kind : V → Shape) (fields : V → K → Option V) (edit : Edit V)
    (held new : Option V) : Prop :=
  match edit, held with
  | .Set value, _ => new = some value
  | .Remove, _ => new = none
  /- An object with the entries of the other one, and the ones that it had besides. -/
  | .Merge other, held => ∃ after, new = some after ∧ kind after = .Object ∧
      ∀ k, fields after k = (fields other k).or (held.bind (fields · k))
  | .Add by_, none => ∃ v, json.of_integer by_ = ok v ∧ new = some v
  /- The exact sum, of an integer. -/
  | .Add by_, some held => ∃ n, json.integer held = ok n ∧ match n with
      | some n => ∃ total v, total.val = n.val + by_.val ∧ json.of_integer total = ok v ∧ new = some v
      | none => ∃ v, json.float_sum held by_ = ok (some v) ∧ new = some v
  | .Append value in_list, none =>
      if kind value = .Text ∧ in_list = false then new = some value
      else ∃ v, json.list value = ok v ∧ new = some v
  | .Append value _, some held =>
      if kind held = .List then ∃ v, json.push held value = ok v ∧ new = some v
      else if kind held = .Text then kind value = .Text ∧
        ∃ v, json.push_text held value = ok v ∧ new = some v
      else kind held = .Null ∧ if kind value = .Text then new = some value
        else ∃ v, json.list value = ok v ∧ new = some v

theorem first_is (values : Values json kind fields) (value : V) (in_list : Bool) :
    ∃ v, first json value in_list = ok v ∧
      if kind value = .Text ∧ in_list = false then v = value else json.list value = ok v := by
  obtain ⟨one, makes⟩ := values.list value
  by_cases text : kind value = .Text
  · cases in_list with
    | true => exact ⟨one, by simp [first, values.shape, text, makes], by simp [makes]⟩
    | false => exact ⟨value, by simp [first, values.shape, text], by simp [text]⟩
  · refine ⟨one, ?_, by simp [text, makes]⟩
    cases shape : kind value <;> simp_all [first, values.shape]

/-- **One operation on one value**: it is done as `Made` says, or it changes nothing. -/
theorem made_is (values : Values json kind fields) (edit : Edit V) (fits : Fits edit) (held : Option V) :
    ∃ new why, made json edit held = ok (new, why) ∧
      (why = none → Made json kind fields edit held new) ∧
      (why ≠ none → new = held ∧ held ≠ none) := by
  cases edit with
  | Set value => exact ⟨some value, none, rfl, fun _ => rfl, by simp⟩
  | Remove => exact ⟨none, none, rfl, fun _ => rfl, by simp⟩
  | Merge other =>
    obtain ⟨outer, makes, is, same, -⟩ := object_of_is values held
    obtain ⟨after, puts, is', all⟩ := values.put_all outer other is
    exact ⟨some after, none, by simp [made, makes, puts],
      fun _ => ⟨after, rfl, is', fun k => by rw [all, same]⟩, by simp⟩
  | Add by_ => cases held with
    | none =>
      obtain ⟨v, makes⟩ := values.of_integer by_
      exact ⟨some v, none, by simp [made, makes], fun _ => ⟨v, makes, rfl⟩, by simp⟩
    | some held =>
      obtain ⟨n, reads, small⟩ := values.integer held
      cases n with
      | none =>
        obtain ⟨total, adds⟩ := values.float_sum held by_
        cases total with
        | none =>
          exact ⟨some held, some (.NoNumber (kind held)), by simp [made, reads, adds, values.shape],
            nofun, by simp⟩
        | some total =>
          exact ⟨some total, none, by simp [made, reads, adds],
            fun _ => ⟨none, reads, total, adds, rfl⟩, by simp⟩
      | some n =>
        obtain ⟨total, adds, exact_⟩ := sum_exact n by_ (small n rfl) fits
        cases total with
        | none =>
          exact ⟨some held, some (.NoNumber (kind held)), by simp [made, reads, adds, values.shape],
            nofun, by simp⟩
        | some total =>
          obtain ⟨v, makes⟩ := values.of_integer total
          exact ⟨some v, none, by simp [made, reads, adds, makes],
            fun _ => ⟨some n, reads, total, v, exact_, makes, rfl⟩, by simp⟩
  | Append value in_list => cases held with
    | none =>
      obtain ⟨v, makes, is⟩ := first_is values value in_list
      refine ⟨some v, none, by simp [made, makes], fun _ => ?_, by simp⟩
      simp only [Made]
      split at is
      · rename_i h; rw [ite_eq_left h, is]
      · rename_i h; rw [ite_eq_right h]; exact ⟨v, is, rfl⟩
    | some held =>
      obtain ⟨v, makes, is⟩ := first_is values value false
      obtain ⟨more, pushes⟩ := values.push held value
      obtain ⟨longer, joins⟩ := values.push_text held value
      cases shape : kind held with
      | List => exact ⟨some more, none, by simp [made, values.shape, shape, pushes],
          fun _ => by simp [Made, shape, pushes], by simp⟩
      | Text =>
        by_cases text : kind value = .Text
        · exact ⟨some longer, none, by simp [made, values.shape, shape, text, joins],
            fun _ => by simp [Made, shape, text, joins], by simp⟩
        · refine ⟨some held, some (.NoText (kind value)), ?_, nofun, by simp⟩
          cases other : kind value <;> simp_all [made, values.shape]
      | Null =>
        refine ⟨some v, none, by simp [made, values.shape, shape, makes], fun _ => ?_, by simp⟩
        simp only [Made, shape]
        split at is
        · rename_i h; simp [h.1, is]
        · rename_i h
          have : kind value ≠ .Text := fun text => h ⟨text, rfl⟩
          simp [this, is]
      | Boolean | Number | Object =>
        exact ⟨some held, some (.Full (kind held)), by simp [made, values.shape, shape], nofun, by simp⟩

/-! ## A value in a value -/

/-- The two paths part: none of the two is on the way to the other. -/
def Beside : List K → List K → Prop
  | one :: rest, other :: rest' => one ≠ other ∨ Beside rest rest'
  | _, _ => False

/-- **One operation at a path**: `made_is` holds of what is there, whatever is beside it is as it was,
and an operation that was not done changed nothing at all. -/
theorem at_is (values : Values json kind fields) (edit : Edit V) (fits : Fits edit) :
    ∀ (path : List K) (held : Option V), ∃ new why,
      «at» json (keys K) held path edit = ok (new, why) ∧
      made json edit (look fields held path) = ok (look fields new path, why) ∧
      (why ≠ none → new = held) ∧
      (∀ other, Beside path other → look fields new other = look fields held other) ∧
      (path ≠ [] → new ≠ none)
  | [], held => by
    obtain ⟨new, why, ends, -, fails⟩ := made_is values edit fits held
    refine ⟨new, why, ?_, ends, fun h => (fails h).1, by simp [Beside], by simp⟩
    rw [«at»]; simp [keys, ends]
  | key :: rest, held => by
    obtain ⟨outer, makes, is, same, stays⟩ := object_of_is values held
    obtain ⟨others, takes, is', kept, back, nothing⟩ := values.take outer key is
    obtain ⟨new, why, ends, does, fails, beside, -⟩ := at_is values edit fits rest (fields outer key)
    have there : look fields held (key :: rest) = look fields (fields outer key) rest := by
      simp only [look, same]
    -- What was at the key goes back in its place.
    have finish : ∃ after, (match new with
          | none => json.leave_out others key
          | some inner => json.put others key inner) = ok after ∧
        fields after key = new ∧ (∀ o, o ≠ key → fields after o = fields outer o) := by
      cases new with
      | none =>
        obtain ⟨after, removes, -, all⟩ := values.leave_out others key is'
        exact ⟨after, removes, by simp [all], fun o other => by rw [all, ite_eq_right other, kept o other]⟩
      | some inner =>
        obtain ⟨after, puts, -, all⟩ := values.put others key inner is'
        exact ⟨after, puts, by simp [all], fun o other => by rw [all, ite_eq_right other, kept o other]⟩
    obtain ⟨after, puts, at_key, beside_key⟩ := finish
    refine ⟨some after, why, ?_, ?_, fun failed => ?_, fun other apart => ?_, by simp⟩
    · rw [«at»]
      simp only [keys, List.head?_cons, bind_ok, makes, takes, uncurry_apply_pair, List.tail_cons] at *
      rw [ends]
      cases new <;> simp only [bind_ok, uncurry_apply_pair, puts]
    · rw [there, does]; simp only [look, Option.bind_some, at_key]
    · have same_inner := fails failed
      -- It fails only for something that is there, so every one on the way was an object.
      have some_there : look fields (fields outer key) rest ≠ none := by
        obtain ⟨_, why', ends', -, fails'⟩ := made_is values edit fits (look fields (fields outer key) rest)
        rw [does] at ends'
        obtain ⟨-, rfl⟩ := Prod.mk.inj (Result.ok_injective ends')
        exact (fails' failed).2
      have inner_there : fields outer key ≠ none := fun h => some_there (by rw [h, look_none])
      obtain ⟨inner, inner_is⟩ := Option.ne_none_iff_exists'.1 inner_there
      rw [same] at inner_there
      cases held with
      | none => simp at inner_there
      | some v =>
        have object : kind v = .Object := Classical.byContradiction fun h =>
          inner_there (by simpa using values.none v key h)
        have outer_is := stays v rfl object
        subst outer_is
        have := back inner inner_is
        rw [same_inner, inner_is] at puts
        simp only [this] at puts
        rw [Result.ok_injective puts]
    · cases other with
      | nil => exact apart.elim
      | cons one more =>
        simp only [look, Option.bind_some]
        by_cases here : one = key
        · subst here
          rw [at_key, ← same]
          exact beside more (apart.resolve_left fun h => h rfl)
        · rw [beside_key one here, same]

/-! ## An update -/

/-- What one operation makes of the value of the entry, when it is done. -/
def Done (json : Json V K) (kind : V → Shape) (fields : V → K → Option V) (path : List K)
    (edit : Edit V) (is_new : Bool) (held value : V) : Prop :=
  if path = [] then
    ∃ new, Made json kind fields edit (if is_new then none else some held) new ∧
      -- An update never removes the entry itself: what is removed leaves `null`.
      match new with
      | some new => value = new
      | none => kind value = .Null
  else Made json kind fields edit (look fields (some held) path) (look fields (some value) path) ∧
    ∀ other, Beside path other → look fields (some value) other = look fields (some held) other

/-- Only a merge makes the object that its path starts from. -/
theorem no_object (values : Values json kind fields) (key : K) (rest : List K) (edit : Edit V)
    (other : ∀ value, edit ≠ .Merge value) (held : V) (is_new : Bool) (object : kind held ≠ .Object) :
    edited json (keys K) held is_new (key :: rest) edit = ok (held, some (.NoObject (kind held))) := by
  have shape := values.shape held
  generalize kind held = found at *
  cases edit with
  | Merge value => exact absurd rfl (other value)
  | _ =>
    cases found <;> first
      | exact absurd rfl object
      | simp only [edited, keys, bind_ok, List.head?_cons, core.option.Option.is_none, shape,
          Option.isNone_some, ite_true, ite_false, Bool.false_eq_true]

theorem edited_is (values : Values json kind fields) (path : List K) (edit : Edit V) (fits : Fits edit)
    (held : V) (is_new : Bool) :
    ∃ value why, edited json (keys K) held is_new path edit = ok (value, why) ∧
      (why = none → Done json kind fields path edit is_new held value) ∧
      (why ≠ none → value = held) := by
  -- What it starts from, when it is not refused at once.
  let start := if path = [] then (if is_new then none else some held) else some held
  obtain ⟨new, why, ends, does, fails, beside, some_⟩ := at_is values edit fits path start
  obtain ⟨null, makes, is_null⟩ := values.null
  have goes : ∃ value, (do
        let (value, why) ← «at» json (keys K) start path edit
        match value with
        | none => do
          let t ← json.null
          ok (t, why)
        | some value1 => ok (value1, why)) = ok (value, why) ∧
      (why = none → Done json kind fields path edit is_new held value) ∧
      (why ≠ none → value = held) := by
    refine ⟨new.getD null, ?_, fun done => ?_, fun failed => ?_⟩
    · rw [ends]
      cases new <;> simp [makes]
    · subst done
      have made_ : Made json kind fields edit (look fields start path) (look fields new path) := by
        obtain ⟨_, _, ends', made_, -⟩ := made_is values edit fits (look fields start path)
        rw [does] at ends'
        obtain ⟨rfl, rfl⟩ := Prod.mk.inj (Result.ok_injective ends')
        exact made_ rfl
      unfold Done
      by_cases whole : path = []
      · subst whole
        simp only [ite_true]
        refine ⟨new, by simpa [start, look] using made_, ?_⟩
        cases new with
        | none => exact is_null
        | some new => rfl
      · obtain ⟨value, is⟩ := Option.ne_none_iff_exists'.1 (some_ whole)
        subst is
        simp only [whole, ite_false, start] at made_ beside ⊢
        exact ⟨made_, beside⟩
    · have same := fails failed
      subst same
      by_cases whole : path = []
      · subst whole
        obtain ⟨_, _, ends', -, fails'⟩ := made_is values edit fits start
        simp only [look] at does
        rw [does] at ends'
        obtain ⟨rfl, rfl⟩ := Prod.mk.inj (Result.ok_injective ends')
        have there := (fails' failed).2
        cases is_new <;> simp [start] at there ⊢
      · simp [start, whole]
  obtain ⟨value, goes, rest⟩ := goes
  have refused : ∀ why, edited json (keys K) held is_new path edit = ok (held, some why) →
      ∃ value why, edited json (keys K) held is_new path edit = ok (value, why) ∧
      (why = none → Done json kind fields path edit is_new held value) ∧
      (why ≠ none → value = held) := fun why is => ⟨held, some why, is, nofun, fun _ => rfl⟩
  -- Without a refusal it goes on from `start`.
  have go_on : edited json (keys K) held is_new path edit = (do
        let (value, why) ← «at» json (keys K) start path edit
        match value with
        | none => do
          let t ← json.null
          ok (t, why)
        | some value1 => ok (value1, why)) →
      ∃ value why, edited json (keys K) held is_new path edit = ok (value, why) ∧
      (why = none → Done json kind fields path edit is_new held value) ∧
      (why ≠ none → value = held) := fun is => ⟨value, why, is.trans goes, rest⟩
  by_cases object : kind held = .Object
  · refine go_on ?_
    cases path <;> cases edit <;> cases is_new <;>
      simp [edited, keys, core.option.Option.is_none, values.shape, object, start] <;> rfl
  · cases path with
    | nil => cases edit with
      | Merge other =>
        refine refused .Ignored ?_
        cases is : kind held <;>
          simp_all [edited, keys, core.option.Option.is_none, values.shape]
      | _ =>
        refine go_on ?_
        cases is_new <;> simp [edited, keys, core.option.Option.is_none, start] <;> rfl
    | cons key rest => cases edit with
      | Merge other =>
        refine go_on ?_
        simp only [edited, keys, bind_ok, List.head?_cons, core.option.Option.is_none, start,
          Option.isNone_some, reduceCtorEq, ite_false, Bool.false_eq_true]
        rfl
      | _ => exact refused _ (no_object values key _ _ (fun _ h => by cases h) held is_new object)

/-- The operations of an update, and why the ones that were not done were not. -/
def todo (K V : Type) : Operations (List (List K × Edit V) × List Why) V (List K) where
  next
    | ([], said) => ok (none, ([], said))
    | (one :: rest, said) => ok (some one, (rest, said))
  refuse | (rest, said), why => ok (rest, said ++ [why])

/-- One operation after the other: each one is done to what the ones before it left, or refused. -/
inductive Runs (json : Json V K) (kind : V → Shape) (fields : V → K → Option V) :
    Bool → V → List (List K × Edit V) → V → List Why → Prop where
  | nil {is_new value} : Runs json kind fields is_new value [] value []
  | done {is_new held value last path edit rest said} :
      Done json kind fields path edit is_new held value →
      Runs json kind fields false value rest last said →
      Runs json kind fields is_new held ((path, edit) :: rest) last said
  | refused {is_new held last path edit rest said} (why) :
      Runs json kind fields is_new held rest last said →
      Runs json kind fields is_new held ((path, edit) :: rest) last (why :: said)

/-- **An update** comes to its end, and does its operations one after the other. It starts from `{}` when
nothing is there. -/
theorem apply_ends (values : Values json kind fields) (held : Option V)
    (all : List (List K × Edit V)) (fits : ∀ one ∈ all, Fits one.2) :
    ∃ start last said, apply json (keys K) (todo K V) held (all, []) = ok (last, ([], said)) ∧
      (match held with
        | some held => start = held
        | none => kind start = .Object ∧ ∀ k, fields start k = none) ∧
      Runs json kind fields held.isNone start all last said := by
  have loops : ∀ (all : List (List K × Edit V)) (is_new : Bool) (value : V) (before : List Why),
      (∀ one ∈ all, Fits one.2) →
      ∃ last said, loop (fun (operations, is_new, value) =>
          apply_loop.body json (keys K) (todo K V) operations is_new value)
          ((all, before), is_new, value) = ok (last, ([], before ++ said)) ∧
        Runs json kind fields is_new value all last said := by
    intro all
    induction all with
    | nil =>
      intro is_new value before _
      exact ⟨value, [], loop_done (by simp [apply_loop.body, todo]), .nil⟩
    | cons one rest ih =>
      intro is_new value before fits
      obtain ⟨path, edit⟩ := one
      obtain ⟨after, why, ends, done, failed⟩ :=
        edited_is values path edit (fits _ (.head _)) value is_new
      cases why with
      | none =>
        obtain ⟨last, said, goes, runs⟩ := ih false after before fun one mem => fits one (.tail _ mem)
        exact ⟨last, said, (loop_cont (by simp [apply_loop.body, todo, ends])).trans goes,
          .done (done rfl) runs⟩
      | some why =>
        obtain rfl := failed (by simp)
        obtain ⟨last, said, goes, runs⟩ :=
          ih is_new after (before ++ [why]) fun one mem => fits one (.tail _ mem)
        exact ⟨last, why :: said, (loop_cont (by simp [apply_loop.body, todo, ends])).trans
          (goes.trans (by rw [List.append_assoc]; rfl)), .refused why runs⟩
  cases held with
  | some held =>
    obtain ⟨last, said, goes, runs⟩ := loops all false held [] fits
    exact ⟨held, last, said, by simpa [apply, apply_loop, core.option.Option.is_none] using goes, rfl, runs⟩
  | none =>
    obtain ⟨empty, makes, is, no⟩ := values.object
    obtain ⟨last, said, goes, runs⟩ := loops all true empty [] fits
    exact ⟨empty, last, said, by simpa [apply, apply_loop, makes, core.option.Option.is_none] using goes,
      ⟨is, no⟩, runs⟩

end

end State.Edits
