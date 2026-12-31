# pengvin-mod (vendored)

PengVIn's native mod interface crate (`crates/pengvin-mod`, ABI 1.4), copied unchanged from
PengVIn commit `bd66bedcb0c35edd55cee7e90a3a0a9e207dce47` (2026-12-19), except `Cargo.toml`, which
writes out the values it inherited from PengVIn's workspace, and `src/programs.rs`, whose
`Programs::start` is left out on Windows.

PengVIn is licensed under the GNU General Public License v3.0 or later; see `LICENSE` here.
Upstream: PengVIn on Radicle (`pengvin update`).

To refresh it, copy `crates/pengvin-mod/src` and `include` from a newer PengVIn source tree.
