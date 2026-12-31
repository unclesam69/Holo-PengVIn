//! A log for each mod, `<mods>/.logs/<id>.log`, begun anew with every start; what is wrong is said in EngineHook's own log too.

use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

pub(crate) const ERROR: u8 = 0;
pub(crate) const WARN: u8 = 1;
pub(crate) const INFO: u8 = 2;

/// A line in EngineHook's log.
pub(crate) fn host(level: u8, text: &str) {
    if let Some(t) = crate::title() {
        let line = format!("native mods: {text}");
        // SAFETY: the text is only read during the call.
        unsafe { (t.log)(level, line.as_ptr(), line.len()) };
    }
}

pub(crate) struct Log {
    file: Mutex<Option<File>>,
    since: Instant,
    id: String,
}

impl Log {
    pub(crate) fn begin(folder: &Path, id: &str) -> Self {
        let _ = std::fs::create_dir_all(folder);
        let at = folder.join(format!("{id}.log"));
        // The last run's is kept beside it: a crash is looked into after the next start.
        let _ = std::fs::rename(&at, folder.join(format!("{id}.last.log")));
        let file = File::create(&at).inspect_err(|e| host(WARN, &format!("no log at {}: {e}", at.display()))).ok();
        Self { file: Mutex::new(file), since: Instant::now(), id: id.to_owned() }
    }

    pub(crate) fn line(&self, level: u8, text: &str) {
        let mark = ["ERROR ", "WARN  ", "", "debug "][usize::from(level.min(3))];
        if let Some(f) = self.file.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let _ = writeln!(f, "{:9.3} {mark}{text}", self.since.elapsed().as_secs_f64());
        }
        if level <= WARN {
            host(level, &format!("{}: {text}", self.id));
        }
    }
}
