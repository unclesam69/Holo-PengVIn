//! A lead's lines in another voice, exchanged while the game reads them.
//!
//! The game keeps every spoken line as one uncompressed block of Opus packets in its archives. A voice
//! file of ours holds a new block of the same size and packet layout for each of them, with the place it
//! belongs to: so lengths, seek tables and lip movements stay right. PengVIn lets us see each read of a
//! file we claimed when it opened, and we put our bytes over the game's. Nothing is written to its files.
//!
//! The file (made by `private/voice/pack_voice.py`; little endian):
//!
//! ```text
//! "HOLOVOX1"  u32 archives
//! per archive: u16 length of its path, the path ("pack/story000/story000.rpf"), u64 its size, u32 lines
//! per line, archive by archive and by offset: u64 offset in the archive, u64 place in this file, u32 size
//! the blocks
//! ```

use std::fs::File;
use std::io::{self, BufReader, Read};
#[cfg(unix)]
use std::os::unix::fs::FileExt as _;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

use pengvin_mod::events::{FileWatcher, ReadInfo, COMPRESSION_NONE};
use pengvin_mod::{Host, LogLevel};

const MAGIC: &[u8; 8] = b"HOLOVOX1";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    offset: u64,
    at: u64,
    size: u32,
}

impl Line {
    fn end(&self) -> u64 {
        self.offset + u64::from(self.size)
    }
}

#[derive(Debug)]
struct Archive {
    path: String,
    size: u64,
    /// By offset, none over another.
    lines: Vec<Line>,
}

#[derive(Debug)]
pub struct Voice {
    file: File,
    archives: Vec<Archive>,
}

/// All of `out` from `at` on, whatever other threads read of the same file.
#[cfg(unix)]
fn read_at(file: &File, out: &mut [u8], at: u64) -> io::Result<()> {
    file.read_exact_at(out, at)
}

#[cfg(windows)]
fn read_at(file: &File, mut out: &mut [u8], mut at: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    while !out.is_empty() {
        match file.seek_read(out, at)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => (out, at) = (&mut out[n..], at + n as u64),
        }
    }
    Ok(())
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Voice {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut r = BufReader::new(&file);
        fn take<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
            let mut b = [0; N];
            r.read_exact(&mut b)?;
            Ok(b)
        }
        if take::<8>(&mut r)? != *MAGIC {
            return Err(bad("not a voice file"));
        }
        let mut archives = Vec::new();
        for _ in 0..u32::from_le_bytes(take(&mut r)?) {
            let mut path = vec![0; u16::from_le_bytes(take(&mut r)?).into()];
            r.read_exact(&mut path)?;
            let path = String::from_utf8(path).map_err(|_| bad("an archive's path isn't text"))?;
            let size = u64::from_le_bytes(take(&mut r)?);
            let n = u32::from_le_bytes(take(&mut r)?) as usize;
            if n as u64 * 20 > len {
                return Err(bad("more lines than the file can hold"));
            }
            archives.push(Archive { path, size, lines: Vec::with_capacity(n) });
        }
        for a in &mut archives {
            for _ in 0..a.lines.capacity() {
                let l = Line { offset: u64::from_le_bytes(take(&mut r)?), at: u64::from_le_bytes(take(&mut r)?), size: u32::from_le_bytes(take(&mut r)?) };
                let after = a.lines.last().map_or(0, Line::end);
                let fits = |at: u64, end: u64| at.checked_add(l.size.into()).is_some_and(|e| e <= end);
                if l.offset < after || !fits(l.offset, a.size) || !fits(l.at, len) {
                    return Err(bad("a line is out of place"));
                }
                a.lines.push(l);
            }
        }
        drop(r);
        Ok(Self { file, archives })
    }

    pub fn lines(&self) -> usize {
        self.archives.iter().map(|a| a.lines.len()).sum()
    }

    /// Which archive the game opened: its number from 1, or 0. One of another size is from another version
    /// of the game, where the lines are elsewhere: left alone.
    fn archive(&self, path: &str, size: u64) -> u64 {
        let path = path.replace('\\', "/").to_ascii_lowercase();
        let is = |a: &Archive| a.size == size && path.strip_suffix(a.path.as_str()).is_some_and(|p| p.is_empty() || p.ends_with(['/', ':']));
        self.archives.iter().position(is).map_or(0, |i| i as u64 + 1)
    }

    /// `bytes` were read from `start` of the archive: puts in what belongs to our lines. Returns how many
    /// lines that touched. A block that can't be read leaves the game's own there.
    fn put(&self, archive: u64, start: u64, bytes: &mut [u8]) -> usize {
        let Some(a) = (archive as usize).checked_sub(1).and_then(|i| self.archives.get(i)) else { return 0 };
        if bytes.is_empty() {
            return 0;
        }
        let end = start.saturating_add(bytes.len() as u64);
        let (mut new, mut n) = (Vec::new(), 0);
        for l in a.lines[a.lines.partition_point(|l| l.end() <= start)..].iter().take_while(|l| l.offset < end) {
            let (from, to) = (l.offset.max(start), l.end().min(end));
            new.resize((to - from) as usize, 0);
            if read_at(&self.file, &mut new, l.at + (from - l.offset)).is_ok() {
                bytes[(from - start) as usize..(to - start) as usize].copy_from_slice(&new);
                n += 1;
            }
        }
        n
    }
}

/// Lives as long as the game: a watcher's call may still begin after it was taken off.
static VOICE: OnceLock<Voice> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(true);
static HEARD: AtomicU32 = AtomicU32::new(0);

/// Whether the lines the game reads from now on get the new voice. (One already in memory stays as it is.)
pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// How many lines were exchanged so far.
pub fn heard() -> u32 {
    HEARD.load(Ordering::Relaxed)
}

/// Takes `name` from the data folder's `mods/voice`, if it is there. No mod brings one along: it is made at
/// home, from recordings that aren't ours to give away.
pub fn look(host: &Host, data: &Path, name: &str) {
    let path = data.join("mods").join("voice").join(name);
    if !path.is_file() {
        return;
    }
    match start(host, &path) {
        Ok(n) => host.log(LogLevel::Info, &format!("{n} spoken lines in another voice, from {name}")),
        Err(e) => host.log(LogLevel::Warn, &format!("the voice stays the game's: {e}")),
    }
}

/// Loads the voice file and begins to watch. To be called while the mod starts, before the game opens its
/// archives. Says how many lines there are.
pub fn start(host: &Host, path: &Path) -> Result<usize, String> {
    let voice = Voice::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let n = voice.lines();
    VOICE.set(voice).map_err(|_| "there already is a voice".to_string())?;
    let watcher = FileWatcher { on_open: Some(on_open), after_read: Some(after_read), ..Default::default() };
    host.world().watch_files(&watcher, 0).ok_or("PengVIn took no file watcher")?;
    Ok(n)
}

unsafe extern "C" fn on_open(_user: usize, path: *const u8, len: usize, size: u64) -> u64 {
    catch_unwind(|| {
        // SAFETY: the host lends the path for this call.
        let path = String::from_utf8_lossy(unsafe { core::slice::from_raw_parts(path, len) });
        VOICE.get().map_or(0, |v| v.archive(&path, size))
    })
    .unwrap_or(0)
}

unsafe extern "C" fn after_read(_user: usize, token: u64, read: *const ReadInfo, out: *mut u8, out_len: usize, filled: usize, _cookie: u64) -> i64 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host lends the description and the destination for this call.
        let read = unsafe { &*read };
        if out.is_null() || read.compression != COMPRESSION_NONE || !ON.load(Ordering::Relaxed) {
            return;
        }
        let Some(voice) = VOICE.get() else { return };
        // SAFETY: as above; `filled` bytes of it are the file's.
        let bytes = unsafe { core::slice::from_raw_parts_mut(out, filled.min(out_len)) };
        HEARD.fetch_add(voice.put(token, read.offset, bytes) as u32, Ordering::Relaxed);
    }));
    filled as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: u64 = 10_000;

    /// Two archives: the first with lines at 100..140 and 140..200, the second with one at 0..50. Line n is
    /// all bytes n.
    fn file(name: &str, change: impl FnOnce(&mut Vec<u8>)) -> std::path::PathBuf {
        let (names, lines) = (["pack/a/a.rpf", "b.rpf"], [vec![(100u64, 40u32), (140, 60)], vec![(0, 50)]]);
        let mut head = MAGIC.to_vec();
        head.extend(2u32.to_le_bytes());
        for (n, l) in names.iter().zip(&lines) {
            head.extend((n.len() as u16).to_le_bytes());
            head.extend(n.as_bytes());
            head.extend(GAME.to_le_bytes());
            head.extend((l.len() as u32).to_le_bytes());
        }
        let (mut at, mut blocks) = (head.len() as u64 + 3 * 20, Vec::new());
        for (n, (offset, size)) in lines.iter().flatten().enumerate() {
            head.extend(offset.to_le_bytes());
            head.extend(at.to_le_bytes());
            head.extend(size.to_le_bytes());
            blocks.extend(std::iter::repeat_n(n as u8 + 1, *size as usize));
            at += u64::from(*size);
        }
        head.extend(blocks);
        change(&mut head);
        let path = std::env::temp_dir().join(format!("holo-voice-{}-{name}", std::process::id()));
        std::fs::write(&path, head).unwrap();
        path
    }

    fn open(name: &str) -> Voice {
        let path = file(name, |_| {});
        let v = Voice::open(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        v
    }

    #[test]
    fn knows_its_archives_by_path_and_size() {
        let v = open("paths");
        assert_eq!(v.lines(), 3);
        assert_eq!(v.archive("pack/a/a.rpf", GAME), 1);
        assert_eq!(v.archive("G:\\Pack\\A\\a.rpf", GAME), 1);
        assert_eq!(v.archive("/games/x/b.rpf", GAME), 2);
        assert_eq!(v.archive("T:b.rpf", GAME), 2);
        assert_eq!(v.archive("/games/x/bb.rpf", GAME), 0, "another file's name ends the same");
        assert_eq!(v.archive("/games/x/b.rpf", GAME + 1), 0, "another version of the game");
    }

    #[test]
    fn puts_in_only_what_belongs_to_a_line() {
        let v = open("put");
        let mut all = vec![0u8; 300];
        assert_eq!(v.put(1, 0, &mut all), 2);
        let want: Vec<u8> = (0..300).map(|i| if (100..140).contains(&i) { 1 } else if (140..200).contains(&i) { 2 } else { 0 }).collect();
        assert_eq!(all, want);
        // Read in any pieces, it comes to the same.
        for step in [1usize, 7, 40, 64, 299] {
            let mut pieces = vec![0u8; 300];
            for (i, p) in pieces.chunks_mut(step).enumerate() {
                v.put(1, (i * step) as u64, p);
            }
            assert_eq!(pieces, want, "in pieces of {step}");
        }
        let mut beside = vec![9u8; 100];
        assert_eq!(v.put(1, 0, &mut beside), 0);
        assert_eq!(v.put(1, 200, &mut beside), 0);
        assert_eq!(v.put(0, 100, &mut beside), 0, "a file nobody claimed");
        assert_eq!(v.put(3, 100, &mut beside), 0);
        assert_eq!(beside, [9; 100]);
        assert_eq!(v.put(2, 0, &mut beside), 1);
        assert_eq!((beside[49], beside[50]), (3, 9));
        assert_eq!(v.put(1, 150, &mut []), 0);
    }

    #[test]
    fn refuses_broken_files() {
        for (name, change) in [
            ("magic", Box::new(|b: &mut Vec<u8>| b[0] = 0) as Box<dyn FnOnce(&mut Vec<u8>)>),
            ("short", Box::new(|b: &mut Vec<u8>| b.truncate(60))),
            ("blocks", Box::new(|b: &mut Vec<u8>| b.truncate(b.len() - 1))),
            ("many", Box::new(|b: &mut Vec<u8>| b[34..38].fill(0xFF))),
        ] {
            let path = file(name, change);
            assert!(Voice::open(&path).is_err(), "{name}");
            std::fs::remove_file(path).unwrap();
        }
    }
}
