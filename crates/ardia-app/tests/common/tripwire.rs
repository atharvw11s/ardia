use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::fmt;

const MAGIC: u64 = 0x3230_4552_4957_5254;
const KINDS: [&str; 15] = [
    "none",
    "file",
    "flush",
    "socket",
    "pipe",
    "process",
    "condition",
    "semaphore",
    "join",
    "lock",
    "sleep",
    "poll",
    "dns",
    "message",
    "library",
];

#[cfg(target_os = "linux")]
fn recorder<F>(name: &CStr) -> Option<F> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
    let found = unsafe { dlsym(std::ptr::null_mut(), name.as_ptr()) };
    (!found.is_null()).then(|| unsafe { std::mem::transmute_copy(&found) })
}

#[cfg(not(target_os = "linux"))]
fn recorder<F>(_name: &CStr) -> Option<F> {
    None
}

#[derive(Clone, Copy)]
struct Table(*const u8);

impl Table {
    fn open() -> Option<Self> {
        let table = recorder::<unsafe extern "C" fn() -> *const u8>(c"ardia_tripwire_table")?;
        let table = Self(unsafe { table() });
        if table.0.is_null() {
            return None;
        }
        assert_eq!(table.u64(0), MAGIC, "the recorder is another version");
        Some(table)
    }

    fn u32(self, at: usize) -> u32 {
        unsafe { self.0.add(at).cast::<u32>().read_volatile() }
    }

    fn u64(self, at: usize) -> u64 {
        unsafe { self.0.add(at).cast::<u64>().read_volatile() }
    }

    fn text(self, at: usize) -> String {
        unsafe { CStr::from_ptr(self.0.add(at).cast()) }
            .to_string_lossy()
            .into_owned()
    }

    fn mark(self) -> u64 {
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        self.u64(56)
    }

    fn modules_at(self) -> usize {
        self.u32(8) as usize
    }

    fn entries_at(self) -> usize {
        self.modules_at() + self.u32(12) as usize * self.u32(20) as usize
    }

    fn journal_at(self) -> usize {
        self.entries_at() + self.u32(16) as usize * self.u32(24) as usize
    }

    fn step(self, number: u64) -> (u32, u32) {
        let at = self.journal_at() + (number % u64::from(self.u32(32))) as usize * 8;
        (self.u32(at), self.u32(at + 4))
    }

    fn frame(self, packed: u64) -> String {
        let (module, offset) = ((packed >> 48) as usize, packed & 0xffff_ffff_ffff);
        if module == 0xffff {
            return "?".into();
        }
        let path = self.text(self.modules_at() + module * self.u32(12) as usize + 48);
        let name = path.rsplit('/').next().unwrap_or_default();
        format!("{name}+{offset:#x}")
    }

    fn wait(self, slot: u32, count: u64) -> Wait {
        let at = self.entries_at() + slot as usize * self.u32(16) as usize;
        let depth = self.u32(at + 20) as usize;
        Wait {
            kind: KINDS.get(self.u32(at + 16) as usize).unwrap_or(&"unknown"),
            call: self.text(at + 32),
            target: self.text(at + 64),
            count,
            stack: (0..depth)
                .map(|index| self.frame(self.u64(at + 184 + index * 8)))
                .collect(),
        }
    }
}

pub struct Watch {
    table: Table,
    thread: u32,
    from: u64,
}

pub fn watch() -> Option<Watch> {
    let Some(table) = Table::open() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "this test needs the recorder: scripts/ci/tripwire.mjs run --all-threads"
        );
        println!("skipped: run this test under scripts/ci/tripwire.mjs run --all-threads");
        return None;
    };
    Some(Watch {
        table,
        thread: this_thread(),
        from: table.mark(),
    })
}

#[cfg(target_os = "linux")]
fn this_thread() -> u32 {
    unsafe extern "C" {
        fn gettid() -> i32;
    }
    unsafe { gettid() }.cast_unsigned()
}

#[cfg(not(target_os = "linux"))]
fn this_thread() -> u32 {
    0
}

impl Watch {
    pub fn finish(self) -> Waits {
        let to = self.table.mark();
        assert_eq!(
            self.table.u64(48),
            0,
            "the recording is full and lost waits"
        );
        assert!(
            to - self.from <= u64::from(self.table.u32(32)),
            "the recording no longer holds the start of this stretch"
        );
        let mut counts = BTreeMap::new();
        for number in self.from..to {
            let (slot, thread) = self.table.step(number);
            if thread == self.thread {
                *counts.entry(slot).or_insert(0) += 1;
            }
        }
        Waits(
            counts
                .into_iter()
                .map(|(slot, count)| self.table.wait(slot, count))
                .collect(),
        )
    }
}

#[derive(Clone)]
pub struct Wait {
    pub kind: &'static str,
    pub call: String,
    pub target: String,
    pub count: u64,
    pub stack: Vec<String>,
}

#[derive(Clone)]
pub struct Waits(pub Vec<Wait>);

impl Waits {
    pub fn on(&self, target: &str) -> Self {
        self.only(|wait| wait.target.contains(target))
    }

    pub fn of(&self, kind: &str) -> Self {
        assert!(KINDS.contains(&kind), "there is no kind {kind}");
        self.only(|wait| wait.kind == kind)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn only(&self, keep: impl Fn(&Wait) -> bool) -> Self {
        Self(self.0.iter().filter(|wait| keep(wait)).cloned().collect())
    }
}

impl fmt::Display for Waits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for wait in &self.0 {
            writeln!(
                f,
                "{} {} {} x{}",
                wait.kind, wait.call, wait.target, wait.count
            )?;
            for frame in &wait.stack {
                writeln!(f, "    {frame}")?;
            }
        }
        Ok(())
    }
}
