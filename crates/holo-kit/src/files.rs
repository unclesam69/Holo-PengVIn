//! The files a mod brings into its data folder when it starts: what it ships (`defaults/`), and what
//! the player had when all of this was one mod, `holo-player-skin`. That is copied, never moved: the
//! old folder stays as it was. Big files are linked, so they take no room twice.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use pengvin_mod::{Host, LogLevel};

use crate::settings::{fnv1a_64, set_mod_key, table};

/// The mod that all of these once were.
const OLD: &str = "holo-player-skin";
/// Its settings file.
const OLD_SETTINGS: &str = "viper_model_replacement.toml";
/// From this size on a file is linked, if it can be.
const BIG: u64 = 1 << 20;

/// Puts a copy of `from` at `to`, whole or not at all. What was there before is replaced, not written
/// into: it may be linked to somewhere else.
fn put(from: &Path, to: &Path, link: bool) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = fs::remove_file(&part);
    let linked = link && fs::metadata(from)?.len() >= BIG && fs::hard_link(from, &part).is_ok();
    let done = if linked { Ok(()) } else { fs::copy(from, &part).map(|_| ()) };
    done.and_then(|()| fs::rename(&part, to)).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// Makes `to` another name of the file `from`, or leaves it alone.
fn share(from: &Path, to: &Path) -> io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = fs::remove_file(&part);
    fs::hard_link(from, &part)?;
    fs::rename(&part, to).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// FNV-1a over a file's bytes (to tell whether a seeded file was changed by the user).
fn file_hash(path: &Path) -> Option<u64> {
    Some(fnv1a_64(&std::fs::read(path).ok()?))
}

/// Copies the settings and model the package ships (`defaults/` beside the library, laid out as
/// the data folder's `mods/`) into the data folder: a missing file is copied; a file the package
/// ships a new version of is replaced only if the user left the earlier copy unchanged (recorded
/// in `mods/.seeded`). Settings are only ever copied when missing.
///
/// Big files are linked: the models are there once, not twice, and one that is still the package's own
/// file needs no reading at the next start.
pub fn seed_defaults(host: &Host, data: &Path) {
    let src = Path::new(host.mod_dir()).join("defaults");
    let dst = data.join("mods");
    let copied = seed(&src, &dst, |what| host.log(LogLevel::Warn, &what));
    if copied > 0 {
        host.log(LogLevel::Info, &format!("installed {copied} bundled file(s) into {}", dst.display()));
    }
}

/// Whether both names are of one and the same file.
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Whether both names are of one and the same file.
#[cfg(windows)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::windows::io::AsRawHandle as _;

    /// `BY_HANDLE_FILE_INFORMATION`: attributes, three times, volume, size, links, index.
    type Info = [u32; 13];
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: *mut core::ffi::c_void, out: *mut Info) -> i32;
    }
    let id = |p: &Path| -> Option<[u32; 3]> {
        let f = fs::File::open(p).ok()?;
        let mut i: Info = [0; 13];
        // SAFETY: an open file and room for what the system writes.
        (unsafe { GetFileInformationByHandle(f.as_raw_handle().cast(), &mut i) } != 0).then_some([i[7], i[11], i[12]])
    };
    matches!((id(a), id(b)), (Some(a), Some(b)) if a == b)
}

/// [`seed_defaults`] from the folder `src` into `dst`: how many files were new there.
fn seed(src: &Path, dst: &Path, warn: impl Fn(String)) -> usize {
    use std::fmt::Write as _;
    if !src.is_dir() {
        return 0;
    }
    let record_path = dst.join(".seeded");
    let record = std::fs::read_to_string(&record_path).unwrap_or_default();
    let seeded = |rel: &str| -> Option<u64> {
        record.lines().find_map(|l| {
            let (h, p) = l.split_once(' ')?;
            (p == rel).then(|| u64::from_str_radix(h, 16).ok()).flatten()
        })
    };
    let mut files = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(src.join(&rel)) else { continue };
        for e in entries.flatten() {
            let r = rel.join(e.file_name());
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(r),
                Ok(t) if t.is_file() => files.push(r),
                _ => {}
            }
        }
    }
    let mut out = String::new();
    let mut copied = 0;
    for rel in files {
        let key = rel.to_string_lossy().replace('\\', "/");
        let (from, to) = (src.join(&rel), dst.join(&rel));
        if let Some(h) = seeded(&key).filter(|_| same_file(&from, &to)) {
            let _ = writeln!(out, "{h:016x} {key}");
            continue;
        }
        let Some(new_hash) = file_hash(&from) else { continue };
        let settings = key.ends_with(".toml");
        let there = file_hash(&to);
        let copy = match there {
            None => true,
            Some(h) if h == new_hash => false,
            Some(h) => !settings && seeded(&key) == Some(h),
        };
        if there == Some(new_hash) && !settings && fs::metadata(&from).is_ok_and(|m| m.len() >= BIG) {
            // The same bytes twice: one file from now on. (Where that can't be, it stays as it is.)
            let _ = share(&from, &to);
        }
        if copy {
            if let Some(parent) = to.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match put(&from, &to, !settings) {
                Ok(_) => copied += 1,
                Err(e) => warn(format!("could not install {key}: {e}")),
            }
        }
        let now = if copy { Some(new_hash) } else { there.filter(|h| *h == new_hash).or(seeded(&key)) };
        if let Some(h) = now {
            let _ = writeln!(out, "{h:016x} {key}");
        }
    }
    let _ = std::fs::write(&record_path, out);
    copied
}

/// What is taken over from the old mod's data folder. Each thing once: what the player deletes or changes
/// afterwards stays that way.
pub struct Carry<'a> {
    host: Option<&'a Host>,
    old: PathBuf,
    data: PathBuf,
    done: Vec<String>,
    new: usize,
}

impl<'a> Carry<'a> {
    pub fn begin(host: &'a Host, data: &Path) -> Self {
        Self::at(Some(host), data.with_file_name(OLD), data)
    }

    fn at(host: Option<&'a Host>, old: PathBuf, data: &Path) -> Self {
        let done = fs::read_to_string(data.join("mods").join(".carried")).unwrap_or_default();
        Self { host, old, data: data.to_path_buf(), done: done.lines().map(String::from).collect(), new: 0 }
    }

    fn log(&self, level: LogLevel, text: &str) {
        if let Some(h) = self.host {
            h.log(level, text);
        }
    }

    fn note(&mut self, what: &str) {
        self.done.push(what.to_string());
        self.new += 1;
    }

    /// A file, both paths from the data folders' `mods`.
    pub fn file(&mut self, from: &str, to: &str) {
        let (src, dst) = (self.old.join("mods").join(from), self.data.join("mods").join(to));
        if src == dst || self.done.iter().any(|d| d == to) || !src.is_file() {
            return;
        }
        if !dst.exists() {
            if let Err(e) = put(&src, &dst, true) {
                self.log(LogLevel::Warn, &format!("could not take over {from}: {e}"));
                return;
            }
        }
        self.note(to);
    }

    /// The files right in the folder `dir` whose name `wanted` says yes to.
    pub fn folder(&mut self, dir: &str, wanted: impl Fn(&str) -> bool) {
        let Ok(entries) = fs::read_dir(self.old.join("mods").join(dir)) else { return };
        let mut names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| wanted(n)).collect();
        names.sort();
        for n in names {
            self.file(&format!("{dir}/{n}"), &format!("{dir}/{n}"));
        }
    }

    /// The old `[mod]` settings that `wanted` says yes to, into the mod's own file `to`.
    pub fn settings(&mut self, to: &str, wanted: impl Fn(&str) -> bool) {
        if self.done.iter().any(|d| d == to) {
            return;
        }
        let Ok(old) = fs::read_to_string(self.old.join("mods").join(OLD_SETTINGS)) else { return };
        let path = self.data.join("mods").join(to);
        let mut text = fs::read_to_string(&path).unwrap_or_default();
        for (k, v) in table(&old, "mod") {
            // (The scripted tests' own keys are only there while one runs.)
            if wanted(&k) && !k.starts_with("cart_test") && k != "cart_autospawn" {
                text = set_mod_key(&text, &k, &v);
            }
        }
        match fs::write(&path, text) {
            Ok(()) => self.note(to),
            Err(e) => self.log(LogLevel::Warn, &format!("could not take over the settings: {e}")),
        }
    }

    /// The hotkeys the player gave to `names`.
    pub fn keys(&mut self, names: &[&str]) {
        const FILE: &str = "viper.toml";
        if self.done.iter().any(|d| d == FILE) {
            return;
        }
        let Ok(old) = fs::read_to_string(self.old.join(FILE)) else { return };
        let path = self.data.join(FILE);
        let mine: Vec<String> = table(&old, "keys").iter().filter(|(k, _)| names.contains(&k.as_str())).map(|(k, v)| format!("{k} = {v}\n")).collect();
        if !mine.is_empty() && !path.exists() {
            if let Err(e) = fs::write(&path, format!("[keys]\n{}", mine.concat())) {
                self.log(LogLevel::Warn, &format!("could not take over the hotkeys: {e}"));
                return;
            }
        }
        self.note(FILE);
    }

    pub fn finish(self) {
        if self.new == 0 {
            return;
        }
        let mut text = self.done.join("\n");
        text.push('\n');
        if let Err(e) = fs::create_dir_all(self.data.join("mods")).and_then(|()| fs::write(self.data.join("mods").join(".carried"), text)) {
            self.log(LogLevel::Warn, &format!("could not note what was taken over: {e}"));
        }
        self.log(LogLevel::Info, &format!("took over {} thing(s) from {}", self.new, self.old.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_over_once_and_leaves_the_old_folder_alone() {
        let root = std::env::temp_dir().join(format!("holo-kit-carry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join(OLD), root.join("horse-cart"));
        fs::create_dir_all(old.join("mods/models")).unwrap();
        fs::create_dir_all(new.join("mods")).unwrap();
        fs::write(old.join("mods/models/Cart.glb"), vec![7u8; BIG as usize + 1]).unwrap();
        fs::write(old.join("mods/models/Cart.anim"), b"small").unwrap();
        fs::write(old.join("mods/models/Holo.glb"), b"hers").unwrap();
        let toml = "[mod]\ncart_glb = \"Mine.glb\"\ncart_autospawn = 45\ncart_test_road = true\nplay_as = \"lucia\"\n";
        fs::write(old.join("mods").join(OLD_SETTINGS), toml).unwrap();
        fs::write(old.join("viper.toml"), "[keys]\nskip_mission = \"F6\"\nhorse_cart = \"RightAlt\"\n").unwrap();
        fs::write(new.join("mods/horse_cart.toml"), "[mod]\n# the look\ncart_glb = \"Shipped.glb\"\ncart_driver = true\n").unwrap();

        let run = || {
            let mut c = Carry::at(None, old.clone(), &new);
            c.folder("models", |n| n.starts_with("Cart"));
            c.file("not/there.txt", "there.txt");
            c.settings("horse_cart.toml", |k| k.starts_with("cart_"));
            c.keys(&["horse_cart"]);
            let n = c.new;
            c.finish();
            n
        };
        assert_eq!(run(), 4);
        let toml_now = fs::read_to_string(new.join("mods/horse_cart.toml")).unwrap();
        assert_eq!(toml_now, "[mod]\n# the look\ncart_glb = \"Mine.glb\"\ncart_driver = true\n");
        assert_eq!(fs::read_to_string(new.join("viper.toml")).unwrap(), "[keys]\nhorse_cart = \"RightAlt\"\n");
        assert_eq!(fs::read(new.join("mods/models/Cart.anim")).unwrap(), b"small");
        assert_eq!(fs::metadata(new.join("mods/models/Cart.glb")).unwrap().len(), BIG + 1);
        assert!(!new.join("mods/models/Holo.glb").exists());

        // The player's changes stay, and what was not there yet still comes.
        fs::remove_file(new.join("mods/models/Cart.anim")).unwrap();
        fs::write(new.join("mods/horse_cart.toml"), "[mod]\n").unwrap();
        fs::create_dir_all(old.join("mods/not")).unwrap();
        fs::write(old.join("mods/not/there.txt"), b"late").unwrap();
        assert_eq!(run(), 1);
        assert!(!new.join("mods/models/Cart.anim").exists());
        assert_eq!(fs::read_to_string(new.join("mods/horse_cart.toml")).unwrap(), "[mod]\n");
        assert_eq!(fs::read(new.join("mods/there.txt")).unwrap(), b"late");
        // Replacing a linked file doesn't reach the old one.
        put(&old.join("mods/models/Holo.glb"), &new.join("mods/models/Cart.glb"), false).unwrap();
        assert_eq!(fs::metadata(old.join("mods/models/Cart.glb")).unwrap().len(), BIG + 1);
        assert_eq!(fs::read_to_string(old.join("mods").join(OLD_SETTINGS)).unwrap(), toml);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bundled_files_are_seeded_once_and_the_users_own_are_kept() {
        let root = std::env::temp_dir().join(format!("holo-seed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (src, dst) = (root.join("defaults"), root.join("mods"));
        let big = |b: u8| vec![b; BIG as usize];
        for d in [src.join("models"), dst.join("models")] {
            fs::create_dir_all(d).unwrap();
        }
        for n in ["New", "Same", "Mine"] {
            fs::write(src.join(format!("models/{n}.tex")), big(1)).unwrap();
        }
        fs::write(src.join("a.toml"), "shipped").unwrap();
        fs::write(dst.join("models/Same.tex"), big(1)).unwrap();
        fs::write(dst.join("models/Mine.tex"), big(9)).unwrap();
        fs::write(dst.join("a.toml"), "mine").unwrap();
        let go = || seed(&src, &dst, |w| panic!("{w}"));
        assert_eq!(go(), 1);
        // A new one and an equal one are the package's own file now; what the user changed stays.
        for n in ["New", "Same"] {
            assert!(same_file(&src.join(format!("models/{n}.tex")), &dst.join(format!("models/{n}.tex"))), "{n}");
        }
        assert_eq!(fs::read(dst.join("models/Mine.tex")).unwrap(), big(9));
        assert_eq!(fs::read_to_string(dst.join("a.toml")).unwrap(), "mine");
        let record = fs::read_to_string(dst.join(".seeded")).unwrap();
        assert_eq!(go(), 0);
        let sorted = |t: &str| { let mut l: Vec<_> = t.lines().map(str::to_owned).collect(); l.sort(); l };
        assert_eq!(sorted(&fs::read_to_string(dst.join(".seeded")).unwrap()), sorted(&record));
        // An update: a whole new package folder. It brings its new file, but not over the user's.
        fs::remove_dir_all(&src).unwrap();
        fs::create_dir_all(src.join("models")).unwrap();
        for n in ["New", "Same", "Mine"] {
            fs::write(src.join(format!("models/{n}.tex")), big(2)).unwrap();
        }
        assert_eq!(fs::read(dst.join("models/New.tex")).unwrap(), big(1));
        assert_eq!(go(), 2);
        assert_eq!(fs::read(dst.join("models/Same.tex")).unwrap(), big(2));
        assert_eq!(fs::read(dst.join("models/Mine.tex")).unwrap(), big(9));
        let _ = fs::remove_dir_all(&root);
    }
}
