//! Music while the wagon is driven, and a coin's clink when a trade is made: whatever Ogg files the
//! player keeps in the mod's `mods/sounds` folder (`ride/*.ogg`, `coin.ogg`). None are shipped. The
//! desktop's own player (`pw-play`) plays them, so nothing here touches the game's audio.

extern crate std;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// Silence before the first tune, and between tunes (s).
const LEAD: f32 = 3.0;
const GAP: f32 = 40.0;

pub struct Music {
    /// `cart_music`: 0 is off, 1 as loud as the file.
    pub volume: f32,
    playing: Option<Child>,
    coin: Option<Child>,
    next: usize,
    quiet: f32,
    last: Option<u64>,
}

impl Default for Music {
    fn default() -> Self {
        Self { volume: 0.35, playing: None, coin: None, next: 0, quiet: LEAD, last: None }
    }
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(String::from(crate::pengvin::data_dir()?)).join("mods").join("sounds"))
}

/// Starts `file`; it ends with the game, however the game ends.
fn play(file: &std::path::Path, volume: f32) -> Option<Child> {
    let made = Command::new("setpriv")
        .args(["--pdeathsig", "TERM", "pw-play"])
        .arg(format!("--volume={:.2}", volume.clamp(0.0, 1.0)))
        .arg(file)
        .env_remove("LD_PRELOAD")
        .env_remove("LD_LIBRARY_PATH")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match made {
        Ok(c) => Some(c),
        Err(e) => {
            viper::log!("music: can't play {}: {e}", file.display());
            None
        }
    }
}

fn stop(child: &mut Option<Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Music {
    /// `riding`: the player has the reins.
    pub fn tick(&mut self, riding: bool) {
        let now = viper_rt::sys::now_ms() as u64;
        let dt = self.last.replace(now).map_or(0.0, |was| now.saturating_sub(was) as f32 / 1000.0).min(0.25);
        if self.coin.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.coin = None;
        }
        if !riding || self.volume <= 0.0 {
            if self.playing.is_some() {
                stop(&mut self.playing);
            }
            self.quiet = LEAD;
            return;
        }
        if let Some(c) = &mut self.playing {
            if matches!(c.try_wait(), Ok(None)) {
                return;
            }
            self.playing = None;
            self.quiet = GAP;
        }
        self.quiet -= dt;
        if self.quiet > 0.0 {
            return;
        }
        self.quiet = GAP;
        let Some(dir) = folder().and_then(|d| std::fs::read_dir(d.join("ride")).ok()) else { return };
        let mut tunes: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ogg")).collect();
        tunes.sort();
        if tunes.is_empty() {
            return;
        }
        let tune = &tunes[self.next % tunes.len()];
        self.next += 1;
        viper::log!("music: {}", tune.display());
        self.playing = play(tune, self.volume);
    }

    pub fn coin(&mut self) {
        if self.volume > 0.0 && self.coin.is_none() {
            self.coin = folder().map(|d| d.join("coin.ogg")).filter(|f| f.is_file()).and_then(|f| play(&f, self.volume));
        }
    }

    pub fn end(&mut self) {
        stop(&mut self.playing);
        stop(&mut self.coin);
    }
}
