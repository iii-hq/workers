import Names

/-!
# What is stored is kept

About `../src/decide/files.rs`: which file a scope has, and how a save goes.

- `encoded_back`: the name of a file says which scope it is of. So two scopes have two names.
- `file_is_its_own`: no two scopes ever have the same file, also on a disk to which `a` and `A` are
  the same.
- `begin_keeps` and `end_keeps`: at every moment, what the disk does not have is owed to it, or is in
  the hands of the one save that goes; and a file is always something that its scope held, whole.
  So a worker that is killed loses what it still owed, and nothing else.

The disk is trusted for this much (`Honest`): a file that was written holds what was written, a
rename puts it in its place all at once or not at all, and a sync that says yes is true.
-/

open Aeneas Aeneas.Std Result

namespace State

/-! ## The name of a file -/

section names

def bytes : state_decide.files.Bytes (List U8) where
  next
    | [] => ok (none, [])
    | byte :: rest => ok (some byte, rest)

def text : state_decide.files.Text (List U8) where
  add out byte := ok (out ++ [byte])

theorem sum_is (a b : U8) (fits : a.val + b.val ≤ 255) :
    ∃ c : U8, a + b = ok c ∧ c.val = a.val + b.val :=
  ends_so (U8.add_spec (by scalar_tac))

theorem rest_is (a b : U8) (fits : b.val ≤ a.val) :
    ∃ c : U8, a - b = ok c ∧ c.val = a.val - b.val := by
  obtain ⟨c, is, holds⟩ := ends_so (U8.sub_spec (x := a) (y := b) fits)
  exact ⟨c, is, by scalar_tac⟩

theorem same_byte {a b : U8} (same : a.val = b.val) : a = b := UScalar.eq_of_val_eq same

theorem digit_is (n : U8) (small : n.val < 16) :
    ∃ d, state_decide.files.digit n = ok d ∧ state_decide.files.value d = ok (some n) := by
  unfold state_decide.files.digit state_decide.files.value
  by_cases less : n.val < 10
  · obtain ⟨d, is, holds⟩ := sum_is 48#u8 n (by scalar_tac)
    obtain ⟨back, was, value⟩ := rest_is d 48#u8 (by scalar_tac)
    obtain rfl : back = n := same_byte (by scalar_tac)
    clear value
    have a : back < 10#u8 := by scalar_tac
    have b : 48#u8 ≤ d := by scalar_tac
    have c : d ≤ 57#u8 := by scalar_tac
    exact ⟨d, by simp only [a, ite_true, is], by simp only [b, c, ite_true, was, bind_ok]⟩
  · obtain ⟨more, less_ten, holds'⟩ := rest_is n 10#u8 (by scalar_tac)
    obtain ⟨d, is, holds⟩ := sum_is 65#u8 more (by scalar_tac)
    obtain ⟨back, was, value⟩ := rest_is d 65#u8 (by scalar_tac)
    obtain ⟨all, sum, value'⟩ := sum_is back 10#u8 (by scalar_tac)
    obtain rfl : all = n := same_byte (by scalar_tac)
    clear value value'
    have a : ¬ all < 10#u8 := by scalar_tac
    have b : 48#u8 ≤ d := by scalar_tac
    have c : ¬ d ≤ 57#u8 := by scalar_tac
    have e : 65#u8 ≤ d := by scalar_tac
    have f : d ≤ 70#u8 := by scalar_tac
    exact ⟨d, by simp only [a, ite_false, less_ten, bind_ok, is],
      by simp only [b, c, e, f, ite_true, ite_false, was, bind_ok, sum]⟩

/-- A byte in two digits, and back. -/
theorem parts_are (b : U8) : ∃ high low : U8, b / 16#u8 = ok high ∧ b % 16#u8 = ok low ∧
    high.val < 16 ∧ low.val < 16 ∧ ∃ most, high * 16#u8 = ok most ∧ most + low = ok b := by
  obtain ⟨high, divides, high_is⟩ := ends_so (U8.div_spec b (y := 16#u8) (by scalar_tac))
  obtain ⟨low, rest, low_is⟩ := ends_so (U8.rem_spec b (y := 16#u8) (by scalar_tac))
  have small : high.val < 16 := by have := b.hBounds; scalar_tac
  obtain ⟨most, times, most_is⟩ := ends_so (U8.mul_spec (x := high) (y := 16#u8) (by scalar_tac))
  obtain ⟨all, sum, all_is⟩ := sum_is most low (by scalar_tac)
  have same : all = b := same_byte (by
    rw [all_is, most_is, high_is, low_is]; exact Nat.div_add_mod' _ _)
  subst same
  exact ⟨high, low, divides, rest, small, low_is ▸ Nat.mod_lt _ (by decide), most, times, sum⟩

/-- `%` does not stand for itself. -/
theorem plain_is (b : U8) : ∃ plain, state_decide.files.is_plain b = ok plain ∧
    (plain = true → b ≠ 37#u8) := by
  by_cases percent : b = 37#u8
  · subst percent
    exact ⟨false, by simp [state_decide.files.is_plain]; rfl, by simp⟩
  · have ends : ∃ plain, state_decide.files.is_plain b = ok plain := by
      unfold state_decide.files.is_plain
      repeat' split
      all_goals exact ⟨_, rfl⟩
    obtain ⟨plain, is⟩ := ends
    exact ⟨plain, is, fun _ => percent⟩

/-- Its byte or bytes in the name of a file. -/
theorem encoded_byte (b : U8) (out rest : List U8) :
    ∃ made : List U8, state_decide.files.encode_loop.body bytes text (b :: rest) out =
        ok (.cont (rest, out ++ made)) ∧
      ∀ back more, state_decide.files.decode_loop.body bytes text (made ++ more) back =
        ok (.cont (more, back ++ [b])) := by
  obtain ⟨plain, is, other⟩ := plain_is b
  cases plain with
  | true =>
    have other : b ≠ 37#u8 := other rfl
    refine ⟨[b], ?_, fun back more => ?_⟩
    · simp [state_decide.files.encode_loop.body, bytes, text, is]
    · simp [state_decide.files.decode_loop.body, bytes, text, other]
  | false =>
    obtain ⟨high, low, divides, rest_, small, small', most, times, sum⟩ := parts_are b
    obtain ⟨one, one_is, one_back⟩ := digit_is high small
    obtain ⟨two, two_is, two_back⟩ := digit_is low small'
    refine ⟨[37#u8, one, two], ?_, fun back more => ?_⟩
    · simp [state_decide.files.encode_loop.body, bytes, text, is, divides, rest_, one_is, two_is]
    · simp [state_decide.files.decode_loop.body, bytes, text, one_back, two_back, times, sum]

/-- **The name of a file says which scope it is of.** -/
theorem encoded_back : ∀ (scope out back : List U8), ∃ made,
    state_decide.files.encode_loop bytes text scope out = ok (out ++ made) ∧
    state_decide.files.decode_loop bytes text made back = ok (some (back ++ scope))
  | [], out, back => ⟨[],
      (loop_done (y := out) (by simp [state_decide.files.encode_loop.body, bytes])).trans (by rw [List.append_nil]),
      (loop_done (y := some back) (by simp [state_decide.files.decode_loop.body, bytes])).trans
        (by rw [List.append_nil])⟩
  | b :: rest, out, back => by
    obtain ⟨made, one, decodes⟩ := encoded_byte b out rest
    obtain ⟨others, ends, all⟩ := encoded_back rest (out ++ made) (back ++ [b])
    refine ⟨made ++ others, (loop_cont one).trans (ends.trans (by rw [List.append_assoc])), ?_⟩
    exact (loop_cont (decodes back others)).trans (all.trans (by rw [List.append_assoc]; rfl))

/-- Two scopes have two names. -/
theorem encoded_apart {a b file : List U8} (one : state_decide.files.encode bytes text a [] = ok file)
    (two : state_decide.files.encode bytes text b [] = ok file) : a = b := by
  obtain ⟨name_a, is_a, back_a⟩ := encoded_back a [] []
  obtain ⟨name_b, is_b, back_b⟩ := encoded_back b [] []
  simp only [state_decide.files.encode, List.nil_append] at one two is_a is_b
  have same : name_a = name_b := by
    have := (is_a.symm.trans (one.trans two.symm)).trans is_b
    simpa using this
  subst same
  simpa using back_a.symm.trans back_b

end names

/-! ## The file of a scope -/

section files
variable {F N : Type}

abbrev File := state_decide.files.File

/-- Who has which file. -/
abbrev Taken (N : Type) := List (N × File)

/-- What the methods of `Files` do. `alike` is the comparison of two names by `is_named`: the names
of two files are the same but for `a` and `A`. -/
structure Looks (files : state_decide.files.Files F N) (taken : F → Taken N)
    (alike : N → N → Prop) : Prop where
  of : ∀ f scope, ∃ file, files.of f scope = ok file ∧
    ∀ one, file = some one ↔ (scope, one) ∈ taken f
  fits : ∀ f scope, ∃ fits, files.fits f scope = ok fits
  is_named : ∀ f scope, ∃ named, files.is_named f scope = ok named ∧
    (named = false → ∀ other, (other, .Named) ∈ taken f → ¬ alike scope other)
  free : ∀ f, ∃ number after, files.free f = ok (number, after) ∧ taken after = taken f ∧
    ∀ other, (other, .Numbered number) ∉ taken f
  add : ∀ f scope file, ∃ after, files.add f scope file = ok after ∧
    taken after = (scope, file) :: taken f

/-- Whether two files are the same one, on a disk to which two names are the same when `same` says so.
A named and a numbered one end in `.bin` and in `.scope`. -/
def SameFile (same : N → N → Prop) (a b : N × File) : Prop :=
  match a.2, b.2 with
  | .Named, .Named => same a.1 b.1
  | .Numbered m, .Numbered n => m = n
  | _, _ => False

/-- No two scopes have the same file. -/
def OwnFiles (same : N → N → Prop) (taken : Taken N) : Prop :=
  ∀ a ∈ taken, ∀ b ∈ taken, SameFile same a b → a.1 = b.1

/-- **A scope's file is its own.** `same` is how this disk compares names: at most as `alike`. It keeps
the file that it has, and a new one is no other's. This holds from the first scope on, and from the
files that were found on the disk: two that are there are two. -/
theorem file_is_its_own {files : state_decide.files.Files F N} {taken : F → Taken N}
    {alike same : N → N → Prop} (looks : Looks files taken alike)
    (coarser : ∀ a b, same a b → alike a b) (both : ∀ a b, same a b → same b a)
    (f : F) (scope : N) (apart : OwnFiles same (taken f)) :
    ∃ file after, state_decide.files.file_of files f scope = ok (file, after) ∧
      (scope, file) ∈ taken after ∧ OwnFiles same (taken after) ∧
      ∀ entry ∈ taken f, entry ∈ taken after := by
  obtain ⟨held, is, holds⟩ := looks.of f scope
  cases held with
  | some file =>
    exact ⟨file, f, by simp [state_decide.files.file_of, is], (holds file).1 rfl, apart,
      fun _ there => there⟩
  | none =>
    -- A new file that is nobody's.
    have new : ∀ g file, taken g = taken f → (∀ entry ∈ taken f, ¬ SameFile same (scope, file) entry) →
        ∃ after, files.add g scope file = ok after ∧ (scope, file) ∈ taken after ∧
          OwnFiles same (taken after) ∧ ∀ entry ∈ taken f, entry ∈ taken after := by
      intro g file equal other
      obtain ⟨after, adds, all⟩ := looks.add g scope file
      rw [equal] at all
      refine ⟨after, adds, by rw [all]; exact .head _, ?_, fun _ there => by rw [all]; exact .tail _ there⟩
      rw [all]
      intro a here b there clash
      rcases List.mem_cons.1 here with rfl | here <;> rcases List.mem_cons.1 there with rfl | there
      · rfl
      · exact absurd clash (other b there)
      · refine absurd ?_ (other a here)
        revert clash
        obtain ⟨_, _ | _⟩ := a <;> cases file <;> simp only [SameFile, imp_self]
        · exact both _ _
        · exact Eq.symm
      · exact apart a here b there clash
    obtain ⟨number, g, frees, equal, nobody⟩ := looks.free f
    obtain ⟨last, adds, mem, fine, more⟩ := new g (.Numbered number) equal (by
      rintro ⟨other, _ | n⟩ there clash
      · exact clash
      · cases (show number = n from clash); exact nobody other there)
    obtain ⟨fits, fits_is⟩ := looks.fits f scope
    obtain ⟨named, named_is, alone⟩ := looks.is_named f scope
    cases fits with
    | false =>
      exact ⟨_, last, by simp [state_decide.files.file_of, is, fits_is, frees, adds], mem, fine, more⟩
    | true => cases named with
      | true =>
        exact ⟨_, last, by simp [state_decide.files.file_of, is, fits_is, named_is, frees, adds], mem,
          fine, more⟩
      | false =>
        obtain ⟨last, adds, mem, fine, more⟩ := new f .Named rfl (by
          rintro ⟨other, _ | n⟩ there clash
          · exact alone rfl other there (coarser _ _ clash)
          · exact clash)
        exact ⟨_, last, by simp [state_decide.files.file_of, is, fits_is, named_is, adds], mem, fine,
          more⟩

/-- A scope that lets its file go leaves the others theirs. -/
theorem gone_is_apart {same : N → N → Prop} {taken after : Taken N} (apart : OwnFiles same taken)
    (less : ∀ entry ∈ after, entry ∈ taken) : OwnFiles same after :=
  fun a here b there => apart a (less a here) b (less b there)

end files

/-! ## A save -/

section save
variable {N E T D : Type}

/-- The store and the disk, as they are at one moment. -/
structure Both (N E : Type) where
  /-- What each scope holds. `none`: nothing. -/
  memory : N → Option E
  /-- What its last good file holds. `none`: it has none. -/
  file : N → Option E
  /-- What is owed to the disk. -/
  owed : N → Prop
  /-- Everything that each scope held at some moment, up to now. -/
  past : N → Option E → Prop

variable [DecidableEq N]

/-- What other calls did to the store meanwhile: each changes one scope, and notes in the same moment
that it is owed (`KvStore::step`; `step_is` proves that the note is not forgotten). -/
inductive Others : Both N E → Both N E → Prop where
  | none (b) : Others b b
  | change {b c} (scope : N) (new : Option E) : Others b c →
      Others b { c with
        memory := fun s => if s = scope then new else c.memory s
        owed := fun s => s = scope ∨ c.owed s
        past := fun s held => (s = scope ∧ held = new) ∨ c.past s held }

/-- What the methods of `Disk` do, with a disk that can be trusted. Before each of them, others may
have changed the store. `holds` is what a file that was written holds. -/
structure Honest (disk : state_decide.files.Disk D N E T) (at_ : D → Both N E) (holds : T → E) :
    Prop where
  take_owed : ∀ d s, ∃ was after b, disk.take_owed d s = ok (was, after) ∧ Others (at_ d) b ∧
    at_ after = if was then { b with owed := fun o => o ≠ s ∧ b.owed o } else b
  owe : ∀ d s, ∃ after b, disk.owe d s = ok after ∧ Others (at_ d) b ∧
    at_ after = { b with owed := fun o => o = s ∨ b.owed o }
  now : ∀ d s, ∃ after, disk.now d s = ok ((at_ after).memory s, after) ∧
    Others (at_ d) (at_ after)
  write : ∀ d s e, ∃ made after, disk.write d s e = ok (made, after) ∧
    Others (at_ d) (at_ after) ∧ ∀ t, made = some t → holds t = e
  publish : ∀ d s t, ∃ there after b, disk.publish d s t = ok (there, after) ∧
    Others (at_ d) b ∧ at_ after =
      if there then { b with file := fun o => if o = s then some (holds t) else b.file o } else b
  abandon : ∀ d t, ∃ after, disk.abandon d t = ok after ∧ Others (at_ d) (at_ after)
  erase : ∀ d s, ∃ gone after b, disk.erase d s = ok (gone, after) ∧ Others (at_ d) b ∧
    at_ after = if gone then { b with file := fun o => if o = s then none else b.file o } else b

/-- **What always holds.** `hand` are the files that the one save that goes has written and not put in
their place yet. `out` is the scope that it reads right now, if there is one. -/
structure Safe (holds : T → E) (hand : N → T → Prop) (out : N → Prop) (b : Both N E) : Prop where
  /-- What the disk does not have is owed to it, or in hand. -/
  owed : ∀ s, b.file s = b.memory s ∨ b.owed s ∨ (∃ t, hand s t) ∨ out s
  /-- What is in hand is what the scope holds, or the scope is owed again. -/
  fresh : ∀ s t, hand s t → some (holds t) = b.memory s ∨ b.owed s
  /-- A file is something that its scope held, whole. So is what a worker that starts again reads. -/
  whole : ∀ s, b.past s (b.file s)
  held : ∀ s, b.past s (b.memory s)
  sent : ∀ s t, hand s t → b.past s (some (holds t))

theorem Others.past {b c : Both N E} (others : Others b c) {s held} (was : b.past s held) :
    c.past s held := by
  induction others with
  | none => exact was
  | change _ _ _ ih => exact .inr ih

theorem Others.file {b c : Both N E} (others : Others b c) : c.file = b.file := by
  induction others with
  | none => rfl
  | change _ _ _ ih => exact ih

theorem Others.trans {a b c : Both N E} (one : Others a b) (two : Others b c) : Others a c := by
  induction two with
  | none => exact one
  | change scope new _ ih => exact .change scope new ih

/-- A scope that was changed meanwhile is owed. -/
theorem Others.same {b c : Both N E} (others : Others b c) (s : N) :
    c.memory s = b.memory s ∨ c.owed s := by
  induction others with
  | none => exact .inl rfl
  | change scope new _ ih =>
    by_cases here : s = scope
    · exact .inr (.inl here)
    · rcases ih with same | owed
      · exact .inl (by simpa [here] using same)
      · exact .inr (.inr owed)

theorem Others.held {b c : Both N E} (others : Others b c) (held : ∀ s, b.past s (b.memory s)) :
    ∀ s, c.past s (c.memory s) := by
  induction others with
  | none => exact held
  | change scope new _ ih =>
    intro s
    by_cases here : s = scope
    · exact .inl ⟨here, by simp [here]⟩
    · exact .inr (by simpa [here] using ih s)

theorem Others.owed {b c : Both N E} (others : Others b c) {s} (owed : b.owed s) : c.owed s := by
  induction others with
  | none => exact owed
  | change _ _ _ ih => exact .inr ih

variable {holds : T → E} {hand : N → T → Prop} {out : N → Prop}

theorem Safe.others {b c : Both N E} (safe : Safe holds hand out b) (others : Others b c) :
    Safe holds hand out c := by
  refine ⟨fun s => ?_, fun s t mine => ?_, fun s => ?_, fun s => ?_,
    fun s t mine => others.past (safe.sent s t mine)⟩
  · rcases others.same s with same | owed
    · rw [others.file, same]
      rcases safe.owed s with there | owed | rest
      · exact .inl there
      · exact .inr (.inl (others.owed owed))
      · exact .inr (.inr rest)
    · exact .inr (.inl owed)
  · rcases others.same s with same | owed
    · rw [same]
      rcases safe.fresh s t mine with fresh | owed
      · exact .inl fresh
      · exact .inr (others.owed owed)
    · exact .inr owed
  · rw [others.file]; exact others.past (safe.whole s)
  · exact others.held safe.held s

omit [DecidableEq N] in
/-- To owe a scope is always safe, also one whose file was in hand. -/
theorem Safe.owe {b : Both N E} (safe : Safe holds hand out b) (scope : N) {less : N → T → Prop}
    (same : ∀ s t, less s t → hand s t) (gone : ∀ s t, hand s t → less s t ∨ s = scope)
    (last : ∀ s, out s → s = scope) :
    Safe holds less (fun _ => False) { b with owed := fun o => o = scope ∨ b.owed o } := by
  refine ⟨fun s => ?_, fun s t mine => ?_, safe.whole, safe.held,
    fun s t mine => safe.sent s t (same s t mine)⟩
  · rcases safe.owed s with there | owed | ⟨t, mine⟩ | here
    · exact .inl there
    · exact .inr (.inl (.inr owed))
    · rcases gone s t mine with mine | here
      · exact .inr (.inr (.inl ⟨t, mine⟩))
      · exact .inr (.inl (.inl here))
    · exact .inr (.inl (.inl (last s here)))
  · rcases safe.fresh s t (same s t mine) with fresh | owed
    · exact .inl fresh
    · exact .inr (.inr owed)

/-- A file, or none, in its place: it is what the scope held, and what it holds if it is not owed. -/
theorem Safe.placed {b : Both N E} (safe : Safe holds hand out b) (scope : N) (new : Option E)
    {less : N → T → Prop} (same : ∀ s t, less s t → hand s t)
    (gone : ∀ s t, hand s t → less s t ∨ s = scope) (last : ∀ s, out s → s = scope)
    (fresh : new = b.memory scope ∨ b.owed scope) (whole : b.past scope new) :
    Safe holds less (fun _ => False)
      { b with file := fun o => if o = scope then new else b.file o } := by
  refine ⟨fun s => ?_, fun s t mine => safe.fresh s t (same s t mine), fun s => ?_, safe.held,
    fun s t mine => safe.sent s t (same s t mine)⟩
  · by_cases here : s = scope
    · subst here
      rcases fresh with fresh | owed
      · exact .inl (by simpa using fresh)
      · exact .inr (.inl owed)
    · rcases safe.owed s with there | owed | ⟨t, mine⟩ | here'
      · exact .inl (by simpa [here] using there)
      · exact .inr (.inl owed)
      · exact .inr (.inr (.inl ⟨t, (gone s t mine).resolve_right here⟩))
      · exact absurd (last s here') here
  · by_cases here : s = scope
    · subst here; simpa using whole
    · simpa [here] using safe.whole s

variable {disk : state_decide.files.Disk D N E T} {at_ : D → Both N E}

/-- **The first half of a save.** What always holds still does. When it gives a file, that is what the
scope held at some moment after the save began. When it gives none, the scope is owed, or its file is
what it held at such a moment. -/
theorem begin_keeps (honest : Honest disk at_ holds) (d : D) (scope : N)
    (safe : Safe holds hand (fun _ => False) (at_ d)) (free : ∀ t, ¬ hand scope t) :
    ∃ made after, state_decide.files.begin disk d scope = ok (made, after) ∧
      Safe holds (fun s t => hand s t ∨ (s = scope ∧ made = some t)) (fun _ => False) (at_ after) ∧
      match (made : Option T) with
      | some t => (at_ after).past scope (some (holds t))
      | none => (at_ after).owed scope ∨ (at_ after).file scope = (at_ after).memory scope := by
  have as_it_was : ∀ {b}, Safe holds hand (fun _ => False) b →
      Safe holds (fun s t => hand s t ∨ (s = scope ∧ (none : Option T) = some t)) (fun _ => False) b := by
    intro b safe
    have : (fun s t => hand s t ∨ (s = scope ∧ (none : Option T) = some t)) = hand := by
      funext s t; simp
    rw [this]; exact safe
  have settled : ∀ {b}, Safe holds hand (fun _ => False) b →
      b.owed scope ∨ b.file scope = b.memory scope := by
    intro b safe
    rcases safe.owed scope with same | owed | ⟨t, mine⟩ | no
    · exact .inr same
    · exact .inl owed
    · exact absurd mine (free t)
    · exact no.elim
  have finish : ∀ {after}, Safe holds hand (fun _ => False) (at_ after) →
      state_decide.files.begin disk d scope = ok (none, after) →
      ∃ made after, state_decide.files.begin disk d scope = ok (made, after) ∧
      Safe holds (fun s t => hand s t ∨ (s = scope ∧ made = some t)) (fun _ => False) (at_ after) ∧
      match (made : Option T) with
      | some t => (at_ after).past scope (some (holds t))
      | none => (at_ after).owed scope ∨ (at_ after).file scope = (at_ after).memory scope :=
    fun safe ends => ⟨none, _, ends, as_it_was safe, settled safe⟩
  obtain ⟨was, d1, b1, takes, others1, is1⟩ := honest.take_owed d scope
  have safe1 := safe.others others1
  cases was with
  | false =>
    simp only [Bool.false_eq_true, ite_false] at is1
    exact finish (is1 ▸ safe1) (by simp [state_decide.files.begin, takes])
  | true =>
    simp only [ite_true] at is1
    -- The scope is not owed any more: it is what this save reads now.
    have safe1 : Safe holds hand (· = scope) (at_ d1) := by
      rw [is1]
      refine ⟨fun s => ?_, fun s t mine => ?_, safe1.whole, safe1.held, safe1.sent⟩
      · by_cases here : s = scope
        · exact .inr (.inr (.inr here))
        · rcases safe1.owed s with same | owed | mine | no
          · exact .inl same
          · exact .inr (.inl ⟨here, owed⟩)
          · exact .inr (.inr (.inl mine))
          · exact no.elim
      · have here : s ≠ scope := fun here => free t (here ▸ mine)
        rcases safe1.fresh s t mine with fresh | owed
        · exact .inl fresh
        · exact .inr ⟨here, owed⟩
    obtain ⟨d2, reads, others2⟩ := honest.now d1 scope
    have safe2 := safe1.others others2
    have owe : ∀ d3, Safe holds hand (· = scope) (at_ d3) →
        ∃ d4, disk.owe d3 scope = ok d4 ∧ Safe holds hand (fun _ => False) (at_ d4) := by
      intro d3 safe3
      obtain ⟨d4, b4, owes, others4, is4⟩ := honest.owe d3 scope
      refine ⟨d4, owes, ?_⟩
      rw [is4]
      exact (safe3.others others4).owe scope (fun _ _ mine => mine) (fun _ _ mine => .inl mine)
        fun _ here => here
    cases now : (at_ d2).memory scope with
    | none =>
      rw [now] at reads
      obtain ⟨gone, d3, b3, removes, others3, is3⟩ := honest.erase d2 scope
      have safe3 := safe2.others others3
      cases gone with
      | true =>
        simp only [ite_true] at is3
        refine finish (after := d3) ?_ (by simp [state_decide.files.begin, takes, reads, removes])
        rw [is3]
        refine safe3.placed scope none (fun _ _ mine => mine) (fun _ _ mine => .inl mine)
          (fun _ here => here) ?_ (others3.past (now ▸ safe2.held scope))
        rcases others3.same scope with same | owed
        · exact .inl (now ▸ same).symm
        · exact .inr owed
      | false =>
        simp only [Bool.false_eq_true, ite_false] at is3
        obtain ⟨d4, owes, safe4⟩ := owe d3 (is3 ▸ safe3)
        exact finish safe4 (by simp [state_decide.files.begin, takes, reads, removes, owes])
    | some entries =>
      rw [now] at reads
      obtain ⟨made, d3, writes, others3, content⟩ := honest.write d2 scope entries
      have safe3 := safe2.others others3
      cases made with
      | none =>
        obtain ⟨d4, owes, safe4⟩ := owe d3 safe3
        exact finish safe4 (by simp [state_decide.files.begin, takes, reads, writes, owes])
      | some t =>
        have content : holds t = entries := content t rfl
        have was : (at_ d3).past scope (some (holds t)) := by
          rw [content]; exact others3.past (now ▸ safe2.held scope)
        refine ⟨some t, d3, by simp [state_decide.files.begin, takes, reads, writes], ?_, was⟩
        refine ⟨fun s => ?_, fun s t' mine => ?_, safe3.whole, safe3.held, fun s t' mine => ?_⟩
        · rcases safe3.owed s with same | owed | ⟨t', mine⟩ | here
          · exact .inl same
          · exact .inr (.inl owed)
          · exact .inr (.inr (.inl ⟨t', .inl mine⟩))
          · exact .inr (.inr (.inl ⟨t, .inr ⟨here, rfl⟩⟩))
        · rcases mine with mine | ⟨rfl, same⟩
          · exact safe3.fresh s t' mine
          · cases same
            rcases others3.same s with same | owed
            · exact .inl (by rw [content, same, now])
            · exact .inr owed
        · rcases mine with mine | ⟨rfl, same⟩
          · exact safe3.sent s t' mine
          · cases same; exact was

/-- **The second half.** What always holds still does, with the file out of hand. When it says that the
scope is in its place, the file is the one that the first half gave. -/
theorem end_keeps (honest : Honest disk at_ holds) (d : D) (scope : N) (file : T)
    (synced : state_decide.files.Synced) (safe : Safe holds hand (fun _ => False) (at_ d))
    (mine : hand scope file) :
    ∃ there after, state_decide.files.end disk d scope file synced = ok (there, after) ∧
      Safe holds (fun s t => hand s t ∧ s ≠ scope) (fun _ => False) (at_ after) ∧
      (there = true → (at_ after).file scope = some (holds file)) ∧
      (there = false → (at_ after).owed scope) := by
  have less : ∀ s t, (hand s t ∧ s ≠ scope) → hand s t := fun _ _ mine => mine.1
  have gone : ∀ s t, hand s t → (hand s t ∧ s ≠ scope) ∨ s = scope := fun s t mine =>
    (Classical.em (s = scope)).elim .inr fun other => .inl ⟨mine, other⟩
  have owe : ∀ d, Safe holds hand (fun _ => False) (at_ d) → ∃ after, disk.owe d scope = ok after ∧
      Safe holds (fun s t => hand s t ∧ s ≠ scope) (fun _ => False) (at_ after) ∧
      (at_ after).owed scope ∧ (at_ after).file = (at_ d).file := by
    intro d safe
    obtain ⟨after, b, owes, others, is⟩ := honest.owe d scope
    refine ⟨after, owes, ?_, by rw [is]; exact .inl rfl, by rw [is]; exact others.file⟩
    rw [is]; exact (safe.others others).owe scope less gone fun _ no => no.elim
  obtain ⟨there, d1, b1, publishes, others1, is1⟩ := honest.publish d scope file
  have safe1 := safe.others others1
  have fresh := safe1.fresh scope file mine
  -- In its place, with or without the note that it is still owed.
  have placed : there = true → Safe holds (fun s t => hand s t ∧ s ≠ scope) (fun _ => False) (at_ d1) ∧
      Safe holds hand (fun _ => False) (at_ d1) ∧ (at_ d1).file scope = some (holds file) := by
    intro yes
    subst yes
    simp only [ite_true] at is1
    rw [is1]
    exact ⟨safe1.placed scope _ less gone (fun _ no => no.elim) fresh (safe1.sent _ _ mine),
      safe1.placed scope _ (fun _ _ mine => mine) (fun _ _ mine => .inl mine) (fun _ no => no.elim)
        fresh (safe1.sent _ _ mine), by simp⟩
  have still : there = false → Safe holds hand (fun _ => False) (at_ d1) := by
    intro no
    subst no
    simp only [Bool.false_eq_true, ite_false] at is1
    rw [is1]; exact safe1
  cases synced with
  | Failed =>
    obtain ⟨d2, discards, others2⟩ := honest.abandon d file
    obtain ⟨after, owes, safe', owed, -⟩ := owe d2 (safe.others others2)
    exact ⟨false, after, by simp [state_decide.files.end, discards, owes], safe', nofun, fun _ => owed⟩
  | Yes =>
    cases there with
    | true =>
      obtain ⟨safe', -, is⟩ := placed rfl
      exact ⟨true, d1, by simp [state_decide.files.end, publishes], safe', fun _ => is, nofun⟩
    | false =>
      obtain ⟨after, owes, safe', owed, -⟩ := owe d1 (still rfl)
      exact ⟨false, after, by simp [state_decide.files.end, publishes, owes], safe', nofun,
        fun _ => owed⟩
  | Unknown =>
    cases there with
    | true =>
      obtain ⟨-, safe', is⟩ := placed rfl
      obtain ⟨after, owes, safe', owed, same⟩ := owe d1 safe'
      exact ⟨true, after, by simp [state_decide.files.end, publishes, owes], safe',
        fun _ => by rw [same]; exact is, nofun⟩
    | false =>
      obtain ⟨after, owes, safe', owed, -⟩ := owe d1 (still rfl)
      exact ⟨false, after, by simp [state_decide.files.end, publishes, owes], safe', nofun,
        fun _ => owed⟩

omit [DecidableEq N] in
/-- **With nothing owed and no save under way, the disk has everything.** -/
theorem all_there {b : Both N E} (safe : Safe holds (fun (_ : N) (_ : T) => False) (fun _ => False) b)
    (none_owed : ∀ s, ¬ b.owed s) : b.file = b.memory := by
  funext s
  rcases safe.owed s with same | owed | ⟨_, no⟩ | no
  · exact same
  · exact absurd owed (none_owed s)
  · exact no.elim
  · exact no.elim

omit [DecidableEq N] in
/-- A store that just read its files. -/
theorem started (files : N → Option E) (past : N → Option E → Prop) (were : ∀ s, past s (files s)) :
    Safe holds (fun (_ : N) (_ : T) => False) (fun _ => False)
      ⟨files, files, fun _ => False, past⟩ :=
  ⟨fun _ => .inl rfl, fun _ _ no => no.elim, were, were, fun _ _ no => no.elim⟩

end save

end State
