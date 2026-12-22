use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::task::{Context, Poll};

use super::*;

const POLLS: usize = 60;
const NOW: &str = "1.0 on 26.7";
const UPDATED: &str = "1.1 on 26.7";

type Names = BTreeSet<String>;

#[derive(Default)]
struct World {
    saved: RefCell<Option<WebkitData>>,
    disk: RefCell<Names>,
    live: RefCell<Names>,
    asked: Cell<usize>,
    refusals: Cell<u32>,
    saves_fail: Cell<bool>,
}

fn next_turn() -> impl Future<Output = ()> {
    let mut waited = false;
    std::future::poll_fn(move |_| {
        if std::mem::replace(&mut waited, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
}

struct FakeStores(Rc<World>);

impl StoreRemover for FakeStores {
    fn remove(&self, store: &str) -> LocalBoxFuture<'static, bool> {
        let (world, store) = (self.0.clone(), store.to_owned());
        assert!(
            !world.live.borrow().contains(&store),
            "asked to remove {store}, which a profile uses"
        );
        assert!(
            matches!(*world.saved.borrow(), Some(WebkitData::Trying(_))),
            "asked to remove {store} before the attempt was saved"
        );
        world.asked.set(world.asked.get() + 1);
        let refusals = world.refusals.get();
        world.refusals.set(refusals >> 1);
        async move {
            next_turn().await;
            if refusals & 1 == 0 {
                world.disk.borrow_mut().remove(&store);
            }
            next_turn().await;
            refusals & 1 == 0
        }
        .boxed_local()
    }
}

impl World {
    fn new(noted: WebkitData) -> Rc<Self> {
        let world = Self::default();
        *world.saved.borrow_mut() = Some(noted);
        *world.disk.borrow_mut() = ["home", "work"].map(str::to_owned).into();
        world.live.borrow_mut().insert("home".to_owned());
        Rc::new(world)
    }

    fn removal(self: &Rc<Self>, running: &str) -> Removal {
        let (live, saving) = (self.clone(), self.clone());
        Removal {
            running: running.to_owned(),
            note: Box::new(move |now| {
                let world = saving.clone();
                async move {
                    next_turn().await;
                    if world.saves_fail.get() {
                        return false;
                    }
                    *world.saved.borrow_mut() = now;
                    next_turn().await;
                    true
                }
                .boxed_local()
            }),
            remover: Box::new(FakeStores(self.clone())),
            in_use: Box::new(move |store| live.live.borrow().contains(store)),
            pause: Box::new(|_| next_turn().boxed_local()),
        }
    }

    fn launch(
        self: &Rc<Self>,
        running: &str,
        polls: usize,
        mut turn: impl FnMut(usize),
    ) -> Option<DataLeft> {
        let noted = self.saved.borrow().clone()?;
        let removal = self.removal(running);
        let mut work = std::pin::pin!(removal.finish("work", noted));
        let mut context = Context::from_waker(std::task::Waker::noop());
        for at in 0..polls {
            turn(at);
            let answer = work.as_mut().poll(&mut context);
            assert!(self.live.borrow().is_subset(&self.disk.borrow()));
            assert!(!self.has("work") || self.in_use() || self.saved.borrow().is_some());
            if let Poll::Ready(left) = answer {
                return Some(left);
            }
        }
        None
    }

    fn whole_launch(self: &Rc<Self>, running: &str) -> DataLeft {
        self.launch(running, POLLS, |_| {}).expect("an answer")
    }

    fn has(&self, store: &str) -> bool {
        self.disk.borrow().contains(store)
    }

    fn in_use(&self) -> bool {
        self.live.borrow().contains("work")
    }

    fn revive(&self) {
        for names in [&self.live, &self.disk] {
            names.borrow_mut().insert("work".to_owned());
        }
    }

    fn died_removing(&self) -> bool {
        matches!(
            *self.saved.borrow(),
            Some(WebkitData::Trying(_) | WebkitData::Told(_))
        )
    }
}

#[test]
fn a_free_store_goes_at_once_and_its_neighbour_stays() {
    let world = World::new(WebkitData::Waiting);
    assert_eq!(world.whole_launch(NOW), DataLeft::Nothing);
    assert!(!world.has("work") && world.has("home"));
    assert_eq!((world.asked.get(), world.saved.take()), (1, None));
}

#[test]
fn a_store_webkit_holds_goes_at_a_later_launch() {
    let world = World::new(WebkitData::Waiting);
    world.refusals.set(u32::MAX);
    for launches in 1..=2 {
        assert_eq!(world.whole_launch(NOW), DataLeft::UntilRestart);
        assert_eq!(world.asked.get(), launches * ROUNDS as usize);
        assert_eq!(*world.saved.borrow(), Some(WebkitData::Waiting));
    }
    world.refusals.set(0);
    assert_eq!(world.whole_launch(NOW), DataLeft::Nothing);
    assert!(!world.has("work") && world.saved.borrow().is_none());
}

#[test]
fn nothing_is_removed_when_the_attempt_cannot_be_saved() {
    let world = World::new(WebkitData::Waiting);
    world.saves_fail.set(true);
    assert_eq!(world.whole_launch(NOW), DataLeft::UntilRestart);
    assert_eq!(world.asked.get(), 0);
    assert_eq!(*world.saved.borrow(), Some(WebkitData::Waiting));
}

#[test]
fn a_launch_that_died_removing_is_not_repeated_until_an_update() {
    let world = World::new(WebkitData::Trying(NOW.to_owned()));
    assert_eq!(world.whole_launch(NOW), DataLeft::UntilUpdate);
    *world.saved.borrow_mut() = Some(WebkitData::Told(NOW.to_owned()));
    for _ in 0..3 {
        assert_eq!(world.whole_launch(NOW), DataLeft::Known);
    }
    assert!(world.asked.get() == 0 && world.has("work"));
    assert_eq!(world.whole_launch(UPDATED), DataLeft::Nothing);
    assert!(!world.has("work") && world.saved.borrow().is_none());
}

#[test]
fn a_part_from_a_newer_build_is_left_as_it_is() {
    let newer = WebkitData::Newer(serde_json::json!({ "queued": 3 }));
    let world = World::new(newer.clone());
    assert_eq!(world.whole_launch(NOW), DataLeft::Refused);
    assert_eq!((world.asked.get(), world.saved.take()), (0, Some(newer)));
}

#[test]
fn a_store_in_use_again_keeps_its_data_and_loses_the_note() {
    for noted in [
        WebkitData::Waiting,
        WebkitData::Trying(NOW.to_owned()),
        WebkitData::Told(NOW.to_owned()),
    ] {
        let world = World::new(noted);
        world.revive();
        assert_eq!(world.whole_launch(NOW), DataLeft::Refused);
        assert!(world.asked.get() == 0 && world.has("work"));
        assert!(world.saved.borrow().is_none());
    }
}

#[test]
fn every_crash_keeps_live_stores_loses_no_note_and_never_dies_twice() {
    let (mut finished, mut died) = (0, 0);
    for refusals in 0..1_u32 << 5 {
        for first_crash in 0..=POLLS {
            for second_crash in 0..=POLLS {
                for revived in [None, Some(0), Some(first_crash / 2), Some(first_crash)] {
                    let world = World::new(WebkitData::Waiting);
                    world.refusals.set(refusals);
                    let first = world.launch(NOW, first_crash, |at| {
                        if revived == Some(at) && world.has("work") {
                            let asked =
                                matches!(*world.saved.borrow(), Some(WebkitData::Trying(_)));
                            if !asked {
                                world.revive();
                            }
                        }
                    });
                    if first == Some(DataLeft::Nothing) {
                        finished += 1;
                        assert!(!world.has("work"));
                    }
                    if revived == Some(first_crash) {
                        world.revive();
                    }
                    for polls in [second_crash, POLLS, POLLS] {
                        let (dead, asked) = (world.died_removing(), world.asked.get());
                        if world.launch(NOW, polls, |_| {}) == Some(DataLeft::UntilUpdate) {
                            assert!(dead);
                            *world.saved.borrow_mut() = Some(WebkitData::Told(NOW.to_owned()));
                        }
                        assert!(
                            !dead || world.asked.get() == asked,
                            "it killed two launches"
                        );
                        died += usize::from(dead);
                    }
                    world.refusals.set(0);
                    let noted = world.saved.borrow().is_some();
                    world.launch(UPDATED, POLLS, |_| {});
                    assert!(world.saved.borrow().is_none());
                    assert!(!noted || world.has("work") == world.in_use());
                    assert!(world.has("work") == world.in_use());
                }
            }
        }
    }
    assert!(finished > 0 && died > 0);
}

#[test]
fn only_the_instance_whose_folder_names_the_stores_may_remove_them() {
    for (scratch, folder_from_env, env_names_folder, owns) in [
        (false, false, false, true),
        (true, true, true, true),
        (false, true, true, true),
        (true, false, false, false),
        (true, false, true, false),
        (false, false, true, false),
    ] {
        assert_eq!(
            owns_store_scope(scratch, folder_from_env, env_names_folder),
            owns
        );
    }
}
