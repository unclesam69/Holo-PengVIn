# Holo and Lawrence on EngineHook (Windows)

EngineHook runs the Xbox build of the game as a native Windows program. It loads no program mods of its own, so
three things are needed:

| Part | Where | What it does |
| --- | --- | --- |
| Feature `native-mods` | `enginehook-3.2.0.patch` | A change to EngineHook's source: before the game's first instruction it loads `enginehook_mods.dll` beside the program. Off in a normal build. |
| The mod host | `host/` | `enginehook_mods.dll`: loads PengVIn mods (`pengvin-mod` ABI 1) from `native-mods/<id>/` beside the program and gives them hooks, script natives, keys, controller, events and a log. |
| The mods | `../mods` | The same source as for PengVIn, built for Windows. |

## Build and install

1. In EngineHook 3.2.0's source folder: `git apply <this folder>/enginehook-3.2.0.patch`, then
   `cargo build --release --features native-mods` with a `CARGO_TARGET_DIR` of its own.
2. Here: `cargo build --release -p enginehook-mods-host -p holo-player-skin -p lawrence`.
3. Put together a folder: `enginehook.exe`, `D3D12/` and the four DLLs beside it from step 1, `enginehook_mods.dll`, and
   `native-mods/holo-player-skin/` and `native-mods/lawrence/`, each with its `.dll` and the mod's `defaults/` folder.

- Off: add `.disabled` to a mod's folder name, or start `enginehook.exe play --no-mods`.
- Settings and models: `native-mods/.data/<id>/mods/`. Logs: `native-mods/.logs/` (the run before is `.last.log`).
- Only for the game's version 1.0.2.1; with another one the mods are left out.

## What is different from PengVIn

- **Buffers are the graphics card's own.** The game keeps Lucia's vertices in video memory only; the mod asks EngineHook for the CPU's
  copy (`win32::buffer_content`). Her own buffers are made by the game's factory for models (`SGA_BUFFER_CREATE_COMPACT`): the
  other one (`SGA_BUFFER_CREATE`) always asks for unordered access, and that is memory the CPU can't write.
- **Mip chains end at 16 x 16.** The game's loader steps through a DDS by whole tiles of 32 x 32 pixels and misreads
  what comes after. PengVIn let that pass, EngineHook stops (`texture-linear-chain`).
- **`VirtualQuery` goes through every page of a region.** On the game's heaps of gigabytes that is milliseconds a question, and the mod
  asks thousands of times a frame. Big regions are kept for a moment (`sys_linux.rs`, `regions`).
- **Keys come from the host.** EngineHook doesn't fill the game's own keyboard table.
- **The menu stands beside EngineHook's counter**, which would cover it.
- Her small sounds go through a wave device of their own (`player_windows.rs`).
- Not here: another voice (`Holo.voice`): the host has no file watcher.

## Testing without the screen

`ENGINEHOOK_WINDOW_OFFSCREEN=1` keeps the window off the screen and out of focus, `ENGINEHOOK_INPUT_REPLAY` plays a tape of controller input
(a `wait` line goes on when `<tape>.go` exists), `ENGINEHOOK_HOME` gives it saves of its own, and
`ENGINEHOOK_MODS_TEST_KEYS=<file>` holds the keys whose numbers (hex) are in the file. ffmpeg's `gfxcapture` takes
the pictures. The mod's own test switches (`debug_camera`, `debug_native`) work as on PengVIn.
