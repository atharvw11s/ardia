#[path = "../common/tripwire.rs"]
mod tripwire;

#[test]
fn the_recorder_answers_what_this_thread_waited_on_between_two_points() {
    let folder = tempfile::tempdir().unwrap();
    let ours = folder.path().join("ours");
    let theirs = folder.path().join("theirs");
    std::fs::write(&ours, "1").unwrap();
    std::fs::write(&theirs, "2").unwrap();

    let Some(quiet) = tripwire::watch() else {
        return;
    };
    let quiet = quiet.finish();
    assert!(quiet.is_empty(), "{quiet}");

    let watch = tripwire::watch().unwrap();
    std::fs::read(&ours).unwrap();
    let worker = std::thread::spawn(move || std::fs::read(theirs).unwrap());
    worker.join().unwrap();
    std::fs::File::open(&ours).unwrap().sync_all().unwrap();
    let waits = watch.finish();

    assert!(!waits.on("ours").of("file").is_empty(), "{waits}");
    assert!(!waits.on("ours").of("flush").is_empty(), "{waits}");
    assert!(!waits.of("join").is_empty(), "{waits}");
    assert!(waits.on("theirs").is_empty(), "{waits}");
}
