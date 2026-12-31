//! The desktop's own player on Linux: `pw-cat`, fed through a pipe.

use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use super::BLOCK;

/// What waits in the pipe is heard that much later: two pages are 43 ms at most.
const PIPE: i32 = 8192;
/// Nothing taken for this long (ms): it hangs.
const STUCK: i32 = 2000;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn poll(fds: *mut PollFd, n: u64, timeout: i32) -> i32;
    fn pthread_sigmask(how: i32, set: *const [u64; 16], old: *mut [u64; 16]) -> i32;
}

/// Writing to a player that has died must be an error here, not the end of the game.
pub fn prepare_thread() {
    const SIG_BLOCK: i32 = 0;
    const SIGPIPE: u32 = 13;
    let mut set = [0u64; 16];
    set[0] = 1 << (SIGPIPE - 1);
    // SAFETY: a signal set is 128 bytes on Linux; only this thread's mask changes.
    unsafe { pthread_sigmask(SIG_BLOCK, &set, core::ptr::null_mut()) };
}

pub struct Player {
    child: Child,
    pipe: Option<ChildStdin>,
}

impl Player {
    /// Starts it from the mixer's own thread: it ends with that (`pdeathsig`), however the game ends.
    pub fn start(more: &[&str]) -> io::Result<Self> {
        const F_SETPIPE_SZ: i32 = 1031;
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "TERM", "pw-cat", "--playback", "--raw", "--format", "s16", "--rate", "48000", "--channels", "2"])
            .args(["--latency", "30ms", "--media-role", "Game"])
            .args(more)
            .arg("-")
            .env_remove("LD_PRELOAD")
            .env_remove("LD_LIBRARY_PATH")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pipe = child.stdin.take();
        if let Some(p) = &pipe {
            // SAFETY: our own end of the pipe.
            unsafe { fcntl(p.as_raw_fd(), F_SETPIPE_SZ, PIPE) };
        }
        Ok(Self { child, pipe })
    }

    /// Waits until there is room: that is the mixer's clock.
    pub fn write(&mut self, block: &[[f32; 2]; BLOCK]) -> io::Result<()> {
        const POLLOUT: i16 = 4;
        let pipe = self.pipe.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut fd = PollFd { fd: pipe.as_raw_fd(), events: POLLOUT, revents: 0 };
        // SAFETY: one descriptor, ours.
        if unsafe { poll(&mut fd, 1, STUCK) } == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut bytes = [0; BLOCK * 4];
        for (b, x) in bytes.chunks_exact_mut(2).zip(block.iter().flatten()) {
            b.copy_from_slice(&((x * 32767.0).round() as i16).to_le_bytes());
        }
        pipe.write_all(&bytes)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // The end of its input: it plays what it has and leaves.
        self.pipe = None;
        for _ in 0..25 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
