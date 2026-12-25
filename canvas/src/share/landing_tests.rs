//! A disk that refuses, and a worker that is stopped, at each step of taking a
//! package in, one after another. Whatever happens, the canvas is as it was or
//! as the package says, and the same package may come again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iii_sealed_package::{Header, SecretKey, unseal};

use super::*;
use crate::folder::boards::Draw;
use crate::folder::model::Note;
use crate::folder::moments::{Trouble, with_trouble};
use crate::folder::{Canvas, What, objects};
use crate::page::kind::tests::png;
use crate::share::{MOST, Sent, pack, pack_rounds};

const THREADS: usize = 8;

/// The engine that receives. Its disk goes with it.
struct Here {
    store: Store,
    folder: tempfile::TempDir,
}

/// What there is of a canvas, for whoever looks at it, and on the disk.
#[derive(Debug, Clone, PartialEq)]
struct State {
    title: String,
    scene: Scene,
    agreed: String,
    rounds: Vec<(u32, String)>,
    last: (u32, Vec<u32>),
    notes: Vec<Note>,
    project: Option<String>,
    nth: u32,
    files: Vec<(String, String)>,
}

fn copied(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        match entry.file_type().unwrap().is_dir() {
            true => copied(&entry.path(), &to),
            false => drop(std::fs::copy(entry.path(), to).unwrap()),
        }
    }
}

/// In memory where there is such a disk: everything here is written safely, and
/// a thousand times.
fn disk() -> tempfile::TempDir {
    let memory = Path::new("/dev/shm");
    match memory.is_dir() {
        true => tempfile::tempdir_in(memory).unwrap(),
        false => tempfile::tempdir().unwrap(),
    }
}

impl Here {
    fn new() -> Self {
        let folder = disk();
        let store = Store::new(folder.path().join("canvas"), |_| {}).unwrap();
        Self { store, folder }
    }

    fn copy(&self) -> Self {
        let folder = disk();
        copied(self.folder.path(), folder.path());
        let store = Store::new(folder.path().join("canvas"), |_| {}).unwrap();
        Self { store, folder }
    }

    /// The worker started again.
    fn again(self) -> Self {
        let store = Store::new(self.folder.path().join("canvas"), |_| {}).unwrap();
        Self { store, ..self }
    }

    fn state(&self) -> Option<State> {
        let state = |canvas: &mut Canvas| {
            assert_eq!(canvas.disk_trouble, None);
            let mut files = Vec::new();
            for folder in ["boards", "assets"] {
                for (name, _) in canvas.dir.files(folder)? {
                    let place = format!("{folder}/{name}");
                    let bytes = std::fs::read(canvas.dir.root().join(&place)).unwrap();
                    files.push((place, objects::sha256(&bytes)));
                }
            }
            let rounds = canvas.round_numbers()?.into_iter();
            let rounds = rounds.map(|n| Ok((n, canvas.round_sha(n)?)));
            Ok(State {
                title: canvas.file.title.clone(),
                scene: canvas.scene(),
                agreed: canvas.agreed()?,
                rounds: rounds.collect::<Res<_>>()?,
                last: (canvas.file.last_round, canvas.file.open_rounds.clone()),
                notes: canvas.file.notes.clone(),
                project: canvas.file.project.clone(),
                nth: canvas.file.came.as_ref().unwrap().nth,
                files,
            })
        };
        let (mut all, unread) = self.store.each(state).unwrap();
        assert!(all.len() < 2 && unread.is_empty(), "{unread:?}");
        all.pop()
    }

    /// The canvas something arrived for, when it isn't all in its place.
    fn arriving(&self) -> Option<PathBuf> {
        let folder = std::fs::read_dir(self.store.folder()).unwrap();
        let mut canvases = folder.map(|one| one.unwrap().path());
        canvases.find(|canvas| canvas.join(".arriving/canvas.json").exists())
    }

    fn path(&self, place: &str) -> PathBuf {
        let (ids, _) = self.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
        self.store.folder_of(&ids[0]).join(place)
    }
}

/// Two engines' keys, and what the first one sent: a canvas, and then what
/// became of it.
struct Trip {
    from: SecretKey,
    to: SecretKey,
    first: Vec<u8>,
    second: Vec<u8>,
    /// All of it once more, after both.
    whole: Vec<u8>,
}

impl Trip {
    fn new() -> Self {
        let there = Here::new();
        let (from, to) = (SecretKey::generate(), SecretKey::generate());
        let store = &there.store;
        let (id, ()) = store.create("Checkout", |_| Ok(())).unwrap();
        let file = |place: &str, bytes: &[u8]| {
            let path = store.folder_of(&id).join(place);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        };
        let round = |title: &str, boards: &[(&str, &str)]| {
            let with = |work: &mut dyn FnMut(&mut Canvas) -> Res<()>| {
                store.with(&id, |canvas| work(canvas)).unwrap();
            };
            with(&mut |canvas| canvas.start_round(title, None, None).map(drop));
            for (board, page) in boards {
                let draw = || Draw {
                    id: (*board).into(),
                    bytes: (*page).into(),
                    ..Draw::default()
                };
                with(&mut |canvas| canvas.draw(draw()).map(drop));
            }
            with(&mut |canvas| canvas.finish(None, Some(title.into())).map(drop));
        };
        file("assets/mug.png", &png(4, 4));
        file("boards/Pay.html", b"<p>Pay");
        round(
            "One",
            &[("cart", "<img src=assets/mug.png>"), ("old", "<p>")],
        );
        round("Two", &[("cart", "<img src=assets/mug.png><p>2")]);
        store.with(&id, |canvas| canvas.agree("", "Pix")).unwrap();

        let keys = (&from, to.public());
        let mut first = Vec::new();
        let packed = store.look(&id, |canvas| pack(canvas, keys, None, MOST, &mut first));
        let sent = packed.unwrap().sent;

        // Something else of everything.
        let path = store.folder_of(&id).join("rounds/003.json");
        let said = std::fs::read_to_string(&path).unwrap();
        assert!(said.contains("\"Two\""));
        std::fs::write(&path, said.replace("\"Two\"", "\"Two, larger\"")).unwrap();
        let more = |canvas: &mut Canvas| {
            canvas.file.title = "Checkout and thanks".into();
            canvas.changed(What::Canvas);
            canvas.agree("Pix\n", "Pix alone")?;
            canvas.remove_boards(&["old".into()])
        };
        store.with(&id, more).unwrap();
        file("assets/mug.png", &png(5, 5));
        file("assets/new.png", &png(6, 6));
        round("Three", &[("done", "<img src=assets/new.png>")]);
        round("Four", &[("cart", "<img src=assets/mug.png><p>4")]);
        let (mut second, mut whole) = (Vec::new(), Vec::new());
        let news = |canvas: &mut Canvas| pack_rounds(canvas, keys, &sent, MOST, &mut second);
        let sent: Sent = store.look(&id, news).unwrap().unwrap().sent;
        let all = |canvas: &mut Canvas| pack(canvas, keys, Some(&sent), MOST, &mut whole);
        store.look(&id, all).unwrap();
        Self {
            from,
            to,
            first,
            second,
            whole,
        }
    }

    fn to(&self, here: &Here, package: &[u8]) -> Res<Arrived> {
        let from = Header::read(&mut &*package).unwrap().from;
        assert_eq!(from, *self.from.public());
        receive(
            &here.store,
            unseal(package, &self.to, &from).unwrap(),
            "Ana",
            Limits::default(),
        )
    }

    /// An engine that has the first one, and something of its own.
    fn arrived(&self) -> Here {
        let here = Here::new();
        let Ok(Arrived::New { canvas_id }) = self.to(&here, &self.first) else {
            panic!("it is good");
        };
        let own = |canvas: &mut Canvas| {
            canvas.file.project = Some("Studio".into());
            canvas.add_note(Note {
                board: Some("cart".into()),
                words: "Larger".into(),
                ..Note::default()
            })
        };
        here.store.with(&canvas_id, own).unwrap();
        here
    }

    /// Takes `package` in on a copy of `here`, once for each step it has and
    /// each thing that goes wrong there. How many steps there are.
    fn at_every_step(&self, here: &Here, package: &[u8]) -> usize {
        let was = here.state();
        let whole = here.copy();
        self.to(&whole, package).unwrap();
        let is = whole.state();
        assert!(is.is_some() && is != was);
        let both = (&was, &is);
        // Most of the time is spent waiting for whoever may be saving.
        let steps = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for trouble in [Trouble::Once, Trouble::Full, Trouble::Stopped] {
                for first in 0..THREADS {
                    let steps = &steps;
                    scope.spawn(move || {
                        let mut each = (first..).step_by(THREADS);
                        let past = each.find(|at| !self.at_step(here, package, both, *at, trouble));
                        steps.fetch_max(past.unwrap() + 1 - THREADS, Ordering::Relaxed);
                    });
                }
            }
        });
        steps.into_inner()
    }

    /// Whether there is such a step.
    fn at_step(
        &self,
        here: &Here,
        package: &[u8],
        (was, is): (&Option<State>, &Option<State>),
        at: usize,
        trouble: Trouble,
    ) -> bool {
        let on = format!("{trouble:?} at step {at}");
        let here = here.copy();
        let work = || {
            let done = self.to(&here, package);
            // Who looks meanwhile sees one of the two.
            let look = |canvas: &mut Canvas| Ok(canvas.scene());
            for scene in here.store.each(look).unwrap().0 {
                let one = |state: &Option<State>| {
                    let scenes = state.as_ref().map(|state| &state.scene);
                    scenes == Some(&scene)
                };
                assert!(one(was) || one(is), "{on}");
            }
            done
        };
        let (done, happened) = with_trouble(at, trouble, work);
        if !happened {
            assert!(matches!(done, Some(Ok(_))), "{on}: {done:?}");
            return false;
        }
        let here = match trouble {
            Trouble::Stopped => here.again(),
            _ => here,
        };
        let state = here.state();
        assert!(state == *was || state == *is, "{on}: {done:?}\n{state:#?}");
        if let Some(Ok(_)) = done {
            assert_eq!(state, *is, "{on}: it said that it is in");
        }
        let again = self.to(&here, package);
        let good = match &again {
            Ok(Arrived::Already { canvas_id }) => canvas_id.is_some() && state == *is,
            Ok(Arrived::New { .. }) => was.is_none(),
            Ok(Arrived::Newer { rounds, .. }) => rounds == &[3, 4, 5, 6] && state == *was,
            _ => false,
        };
        assert!(good, "{on}: {done:?}, and then {again:?}");
        assert_eq!(here.state(), *is, "{on}");
        assert!(!here.path(".arriving").exists(), "{on}");

        // And it is remembered, whatever happened.
        let (ids, _) = here.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
        here.store.delete(&ids[0]).unwrap();
        let after = self.to(&here, package).unwrap();
        assert_eq!(after, Arrived::Already { canvas_id: None }, "{on}");
        assert_eq!(here.state(), None, "{on}");
        true
    }
}

#[test]
fn new_rounds_are_in_or_not_wherever_it_stops() {
    let trip = Trip::new();
    let steps = trip.at_every_step(&trip.arrived(), &trip.second);
    assert!(steps > 40, "{steps}: it writes more than that");
}

#[test]
fn a_whole_canvas_is_in_or_not_wherever_it_stops() {
    let trip = Trip::new();
    assert!(trip.at_every_step(&Here::new(), &trip.first) > 20);
    assert!(trip.at_every_step(&trip.arrived(), &trip.whole) > 40);
}

/// Somebody saves a screen while the worker is stopped in the middle of it.
#[test]
fn what_somebody_drew_since_it_stopped_stays_theirs() {
    let trip = Trip::new();
    let arrived = trip.arrived();
    let mut stopped = 0;
    for at in (0..).step_by(4) {
        let here = arrived.copy();
        let (_, happened) = with_trouble(at, Trouble::Stopped, || trip.to(&here, &trip.second));
        if !happened {
            break;
        }
        let here = here.again();
        let Some(canvas) = here.arriving() else {
            continue;
        };
        stopped += 1;
        std::fs::write(canvas.join("boards/cart.html"), "<p>mine").unwrap();
        let page = |here: &Here| {
            let id = canvas.file_name().unwrap().to_str().unwrap();
            here.store.with(id, |canvas| canvas.page("cart")).unwrap()
        };
        let again = trip.to(&here, &trip.second).unwrap();
        // All of it was in its place, but for the word that says so.
        if matches!(again, Arrived::Already { .. }) {
            assert_eq!(page(&here), "<p>mine", "{at}");
            continue;
        }
        let Arrived::Ask(ask) = again else {
            panic!("{at}: {again:?}");
        };
        assert_eq!(ask.why, Why::Changed);
        assert_eq!(page(&here), "<p>mine", "{at}");
        assert!(matches!(
            trip.to(&here, &trip.whole),
            Ok(Arrived::New { .. })
        ));
        assert_eq!(page(&here), "<p>mine", "{at}");
    }
    assert!(stopped > 5, "{stopped}");
}

/// It is in, the worker stops before it could remember that, and a person
/// throws it away before the package comes again.
#[test]
fn what_is_thrown_away_right_after_it_stopped_stays_away() {
    let trip = Trip::new();
    let mut unknown = 0;
    for at in 0.. {
        let here = Here::new();
        let (_, happened) = with_trouble(at, Trouble::Stopped, || trip.to(&here, &trip.first));
        if !happened {
            break;
        }
        let here = here.again();
        let (ids, _) = here.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
        let Some(id) = ids.first() else {
            continue;
        };
        let key = trip.from.public().to_string();
        let came = here.store.with(id, |canvas| Ok(canvas.file.came.clone()));
        let came = came.unwrap().expect("it says where it came from");
        unknown += usize::from(here.store.taken(&key, &came.canvas).unwrap().is_none());
        // Or it came again before that, and they delete its folder themselves.
        let by_hand = here.copy();
        let again = trip.to(&by_hand, &trip.first).unwrap();
        assert!(matches!(again, Arrived::Already { .. }), "{at}: {again:?}");
        std::fs::remove_dir_all(by_hand.store.folder_of(id)).unwrap();
        here.store.delete(id).unwrap();
        for here in [here, by_hand] {
            let after = trip.to(&here, &trip.first).unwrap();
            assert_eq!(after, Arrived::Already { canvas_id: None }, "{at}");
        }
    }
    assert!(unknown > 0, "it is remembered before it is in");
}

/// The package comes again before anybody looked at the canvas: what began is
/// ended first, and only then is it told what became of it.
#[test]
fn what_began_is_ended_before_the_answer() {
    let trip = Trip::new();
    let arrived = trip.arrived();
    let mut ended = 0;
    for at in (0..).step_by(3) {
        let here = arrived.copy();
        let (_, happened) = with_trouble(at, Trouble::Stopped, || trip.to(&here, &trip.second));
        if !happened {
            break;
        }
        let here = here.again();
        let half = here.arriving().is_some();
        let again = trip.to(&here, &trip.second).unwrap();
        match again {
            Arrived::Already { .. } if half => ended += 1,
            Arrived::Already { .. } => {}
            Arrived::Newer { rounds, .. } => assert!(!half && rounds == [3, 4, 5, 6], "{at}"),
            other => panic!("{at}: {other:?}"),
        }
    }
    assert!(ended > 5, "{ended}");
}

/// All of it is in, and the disk doesn't let what brought it be cleared away:
/// a screen that is moved here since stays where it was put.
#[cfg(unix)]
#[test]
fn what_is_in_isnt_brought_twice() {
    use std::os::unix::fs::PermissionsExt;
    let trip = Trip::new();
    let arrived = trip.arrived();
    let nth = arrived.state().unwrap().nth;
    // The first step at which only the clearing away was left.
    let here = (0..1_000).find_map(|at| {
        let here = arrived.copy();
        with_trouble(at, Trouble::Stopped, || trip.to(&here, &trip.second));
        let is_in = here.arriving().is_some_and(|canvas| {
            let file = std::fs::read(canvas.join("canvas.json")).unwrap();
            let file: serde_json::Value = serde_json::from_slice(&file).unwrap();
            file["came"]["nth"] != nth
        });
        is_in.then(|| here.again())
    });
    let here = here.expect("canvas.json is the last one saved");
    let canvas = here.arriving().unwrap();
    let left = canvas.join(".arriving");
    let lock = |mode| std::fs::set_permissions(&left, PermissionsExt::from_mode(mode)).unwrap();
    lock(0o555);
    let id = canvas.file_name().unwrap().to_str().unwrap();
    let place = |canvas: &mut Canvas| Ok(canvas.file.boards[0].x);
    let moved = |canvas: &mut Canvas| {
        canvas.file.boards[0].x += 5_000;
        canvas.changed(What::Canvas);
        Ok(canvas.file.boards[0].x)
    };
    let put = here.store.with(id, moved).unwrap();
    assert_eq!(here.store.with(id, place).unwrap(), put);
    lock(0o755);
    assert_eq!(here.store.with(id, place).unwrap(), put);
    assert!(!left.exists());
}

/// Somebody deletes a canvas while a package of it arrives. Whichever is first,
/// the package has an answer, and what is deleted stays deleted when the same
/// package comes again.
#[test]
fn a_canvas_is_deleted_while_a_package_of_it_arrives() {
    const RUNS: u32 = 60;
    let trip = Trip::new();
    let arrived = trip.arrived();
    let mine = trip.arrived();
    let id = |here: &Here| {
        let (ids, _) = here.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
        ids[0].clone()
    };
    // The whole of it arrives beside one that went its own way, and the disk
    // refused to remember what that one came in.
    let draw = |canvas: &mut Canvas| canvas.agree("Pix\n", "Mine");
    mine.store.with(&id(&mine), draw).unwrap();
    std::fs::remove_dir_all(mine.store.folder().join("taken_in")).unwrap();

    for (template, package) in [(&arrived, &trip.second), (&mine, &trip.whole)] {
        let id = id(template);
        // Later when the package came after it, and sooner when it was in: each
        // run is near the moment in which one waits for the other, however
        // busy the machine is.
        let mut wait = std::time::Duration::from_millis(1);
        let mut before = 0;
        for run in 0..RUNS {
            let here = template.copy();
            let is_answered = AtomicBool::new(false);
            let (answer, came_first) = std::thread::scope(|scope| {
                let deletes = scope.spawn(|| {
                    std::thread::sleep(wait);
                    here.store.delete(&id).unwrap();
                    is_answered.load(Ordering::Relaxed)
                });
                let answer = trip.to(&here, package);
                is_answered.store(true, Ordering::Relaxed);
                (answer, deletes.join().unwrap())
            });
            before += u32::from(came_first);
            wait = match came_first {
                true => wait * 3 / 4,
                false => wait * 5 / 4,
            };
            let answer = answer.unwrap_or_else(|refused| panic!("{run}: {refused}"));
            let is_in = !matches!(answer, Arrived::Ask(_));
            let (left, _) = here.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
            for id in left {
                here.store.delete(&id).unwrap();
            }
            let again = trip.to(&here, package).unwrap();
            match is_in {
                true => assert_eq!(again, Arrived::Already { canvas_id: None }, "{run}"),
                false => assert_eq!(again, answer, "{run}"),
            }
        }
        assert!(
            (1..RUNS).contains(&before),
            "one was always first: {before}"
        );
    }
}
