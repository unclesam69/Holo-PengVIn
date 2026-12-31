//! The desktop's own mixer on Windows: a wave device of our own beside the game's audio.

use std::ffi::c_void;
use std::io;
use std::time::Duration;

use super::{BLOCK, RATE};

/// Blocks under way: 50 ms at most until something is heard.
const BLOCKS: usize = 5;
/// Nothing taken for this long (ms): it hangs.
const STUCK: u32 = 2000;

const WAVE_MAPPER: u32 = u32::MAX;
const CALLBACK_EVENT: u32 = 0x0005_0000;
const DONE: u32 = 1;

/// `WAVEFORMATEX`, which has no gaps.
#[repr(C, packed)]
struct Format {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    frame: u16,
    bits: u16,
    more: u16,
}

/// `WAVEHDR`.
#[repr(C)]
struct Header {
    data: *mut u8,
    len: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: usize,
    reserved: usize,
}

#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(out: *mut usize, device: u32, format: *const Format, callback: usize, user: usize, flags: u32) -> u32;
    fn waveOutPrepareHeader(wave: usize, header: *mut Header, size: u32) -> u32;
    fn waveOutUnprepareHeader(wave: usize, header: *mut Header, size: u32) -> u32;
    fn waveOutWrite(wave: usize, header: *mut Header, size: u32) -> u32;
    fn waveOutReset(wave: usize) -> u32;
    fn waveOutClose(wave: usize) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(security: *const c_void, manual: i32, set: i32, name: *const u16) -> usize;
    fn WaitForSingleObject(handle: usize, ms: u32) -> u32;
    fn CloseHandle(handle: usize) -> i32;
}

/// Nothing to prepare here.
pub fn prepare_thread() {}

fn checked(what: &str, answer: u32) -> io::Result<()> {
    if answer == 0 { Ok(()) } else { Err(io::Error::other(format!("{what} says {answer}"))) }
}

const SIZE: u32 = size_of::<Header>() as u32;

pub struct Player {
    wave: usize,
    event: usize,
    /// The device keeps pointers to both until it is done with them.
    headers: Box<[Header; BLOCKS]>,
    _data: Box<[[u8; BLOCK * 4]; BLOCKS]>,
    next: usize,
}

impl Player {
    pub fn start(_more: &[&str]) -> io::Result<Self> {
        // SAFETY: an event of our own, set by the device when a block is done.
        let event = unsafe { CreateEventW(core::ptr::null(), 0, 0, core::ptr::null()) };
        if event == 0 {
            return Err(io::Error::last_os_error());
        }
        let format = Format { tag: 1, channels: 2, rate: RATE, bytes_per_second: RATE * 4, frame: 4, bits: 16, more: 0 };
        let mut wave = 0;
        // SAFETY: the format is only read during the call.
        if let Err(e) = checked("waveOutOpen", unsafe { waveOutOpen(&mut wave, WAVE_MAPPER, &format, event, 0, CALLBACK_EVENT) }) {
            // SAFETY: nobody else has it.
            unsafe { CloseHandle(event) };
            return Err(e);
        }
        let mut data = Box::new([[0u8; BLOCK * 4]; BLOCKS]);
        let headers = Box::new(core::array::from_fn(|i| Header {
            data: data[i].as_mut_ptr(),
            len: (BLOCK * 4) as u32,
            recorded: 0,
            user: 0,
            flags: 0,
            loops: 0,
            next: 0,
            reserved: 0,
        }));
        let mut p = Self { wave, event, headers, _data: data, next: 0 };
        for h in p.headers.iter_mut() {
            // SAFETY: header and data stay where they are until `drop`.
            checked("waveOutPrepareHeader", unsafe { waveOutPrepareHeader(wave, h, SIZE) })?;
            // Free to be filled.
            h.flags |= DONE;
        }
        Ok(p)
    }

    /// Whether the device is done with block `i`.
    fn free(&self, i: usize) -> bool {
        // SAFETY: the device writes the flags from a thread of its own.
        unsafe { core::ptr::read_volatile(&self.headers[i].flags) & DONE != 0 }
    }

    /// Waits until there is room: that is the mixer's clock.
    pub fn write(&mut self, block: &[[f32; 2]; BLOCK]) -> io::Result<()> {
        let i = self.next;
        while !self.free(i) {
            // SAFETY: our own event.
            if unsafe { WaitForSingleObject(self.event, STUCK) } != 0 && !self.free(i) {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        let h = &mut self.headers[i];
        for (k, x) in block.iter().flatten().enumerate() {
            let [a, b] = ((x * 32767.0).round() as i16).to_le_bytes();
            // SAFETY: inside the block's data, which the device has given back.
            unsafe {
                h.data.add(2 * k).write(a);
                h.data.add(2 * k + 1).write(b);
            }
        }
        h.flags &= !DONE;
        self.next = (i + 1) % BLOCKS;
        // SAFETY: a prepared header of ours.
        checked("waveOutWrite", unsafe { waveOutWrite(self.wave, h, SIZE) }).inspect_err(|_| h.flags |= DONE)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // It plays what it has and leaves.
        for _ in 0..25 {
            if (0..BLOCKS).all(|i| self.free(i)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: our own device; after the reset it is done with every header.
        unsafe {
            waveOutReset(self.wave);
            for h in self.headers.iter_mut() {
                waveOutUnprepareHeader(self.wave, h, SIZE);
            }
            waveOutClose(self.wave);
            CloseHandle(self.event);
        }
    }
}
