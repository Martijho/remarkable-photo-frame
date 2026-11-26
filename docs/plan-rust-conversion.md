# Plan: Rewrite rmjcd in Rust

## Context

The Python app works but requires Python 3 + Pillow (C extension) on the reMarkable 2.
Pillow is the only real pain — it needs compiled C libs (libpng, libjpeg) for ARM and
isn't trivially installable. A Rust rewrite produces a single static binary: copy it to
the device and run. `rclone` stays (no maintained Rust Jottacloud client exists).

**What is eliminated:** Python runtime, Pillow, uv, pyproject.toml, all Python tests.  
**What stays:** rclone (subprocess), rtcwake (subprocess), systemctl, .env.example.

---

## Repository structure after conversion

```
rmjcd/
├── .cargo/
│   └── config.toml          # cross-compilation target + linker
├── .github/
│   └── workflows/
│       └── ci.yml           # cargo test + cross-compile check
├── assets/
│   └── DejaVuSans.ttf       # embedded font for popup UI (Bitstream Vera license)
├── src/
│   ├── main.rs              # entry point, main loop, signal handling
│   ├── display.rs           # qtfb socket + mmap + RGB565
│   ├── input.rs             # raw Linux evdev touch reader
│   ├── ui.rs                # popup overlay (imageproc + ab_glyph)
│   ├── jottacloud.rs        # rclone subprocess wrapper
│   └── sleep.rs             # rtcwake subprocess wrapper
├── Cargo.toml
├── Cargo.lock               # committed (application, not library)
├── .env.example             # unchanged — same env vars
├── .gitignore               # updated (remove Python entries, add target/)
├── README.md                # updated — Rust build/deploy instructions
├── CONTRIBUTING.md          # updated
└── deploy.sh                # updated — build then scp binary
```

**Removed:** `src/rmjcd/` (Python), `tests/` (Python), `pyproject.toml`, `uv.lock`.  
Rust unit tests live inside each module as `#[cfg(test)]` blocks.

---

## Cargo.toml dependencies

```toml
[package]
name = "rmjcd"
version = "0.1.0"
edition = "2021"

[dependencies]
image       = "0.25"      # image loading, resizing, pixel access
imageproc   = "0.25"      # draw_filled_rect_mut, draw_text_mut
ab_glyph    = "0.2"       # TTF font rasterization (used by imageproc)
memmap2     = "0.9"       # safe mmap wrapper for the qtfb framebuffer
nix         = { version = "0.29", features = ["socket", "uio"] }  # SOCK_SEQPACKET
rand        = "0.8"       # random image selection
dotenvy     = "0.15"      # .env file loading
tracing     = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }

[profile.release]
strip = true
opt-level = "z"           # minimize binary size
lto = true
```

Font is embedded at compile time via `include_bytes!("../assets/DejaVuSans.ttf")`.

---

## Cross-compilation setup

Target: **`armv7-unknown-linux-musleabihf`** (static musl — no glibc dependency on device).

`.cargo/config.toml`:
```toml
[target.armv7-unknown-linux-musleabihf]
linker = "arm-linux-musleabihf-gcc"
```

Install toolchain locally:
```bash
rustup target add armv7-unknown-linux-musleabihf
# Install musl cross-compiler (Debian/Ubuntu):
apt-get install gcc-arm-linux-gnueabihf musl-tools
# Or use the cross crate (Docker-based, simpler):
cargo install cross
cross build --release --target armv7-unknown-linux-musleabihf
```

---

## Module-by-module implementation notes

### `display.rs`

Same protocol as Python `display.py`:
- Connect to `/tmp/qtfb.sock` with `nix::sys::socket` using `SockType::SeqPacket`
- Send 24-byte INIT packet (`struct { type: u32, _pad: [u8; 20] }`)
- Receive shmem key (u32)
- Open `/dev/shm/qtfb.{key:08x}` and `memmap2::MmapMut` it (FB_SIZE = 1404×1872×2)
- Write pixel data, send UPDATE packet

RGB565 conversion: iterate pixels from `image::RgbImage`, apply `(r>>3)<<11 | (g>>2)<<5 | b>>3`.
Letterbox fit: use `image::imageops::resize` + `image::ImageBuffer::new` with black fill.

`Display` struct holds the socket fd and `MmapMut`. `show_image`, `show_popup`, `hide_popup` methods mirror the Python class.

### `input.rs`

Same evdev struct reading:
```rust
#[repr(C)]
struct InputEvent {
    tv_sec:  i32,  // 32-bit ARM: long = 4 bytes
    tv_usec: i32,
    type_:   u16,
    code:    u16,
    value:   i32,
}  // = 16 bytes on target
```

`TouchReader` holds a `File` on `/dev/input/event2`. `drain()` reads available events
non-blocking (via `fcntl O_NONBLOCK` or `poll` with timeout=0), tracks `tracking_id`
transitions, returns `Vec<(u32, u32)>` of new contacts in screen pixels.

For the `select`-equivalent in the main event loop: use `nix::poll::poll` on the touch fd
with a millisecond timeout.

**Note on struct size in CI (64-bit host):** The Rust `InputEvent` struct above is 16 bytes
on 32-bit ARM (the target). On a 64-bit CI host the struct would also be 16 bytes because
we use explicit `i32` (not `c_long`). Tests on CI can use the same struct safely.

### `ui.rs`

`Popup` struct holds `sleep_minutes: u32`, `dropdown_open: bool`, and pre-computed `Rect`
layout (same logic as Python `_Rect`).

`render()` returns an `image::RgbaImage` (1404×1872):
- `imageproc::drawing::draw_filled_rect_mut` for all rectangles
- `imageproc::drawing::draw_text_mut` for all text, using the embedded `ab_glyph::FontArc`
- Text sizes: title 38px, body 30px, small 26px

Font loaded once as a module-level `OnceLock<FontArc>` to avoid re-parsing on every render.

`handle_tap(x, y) -> TapResult` where `TapResult` is an enum:
```rust
enum TapResult { Outside, Next, Quit, SleepChanged(u32), Redraw }
```

This is cleaner than Python's `Optional[str | int]`.

`Display::show_popup` takes `&RgbaImage`, alpha-composites it onto the stored background
`RgbImage`, converts to RGB565, writes to framebuffer.

### `jottacloud.rs`

Direct translation of Python — `std::process::Command` wrapping `rclone lsf` and `rclone copy`.
Filter by extension in Rust (`.ends_with(".jpg")` etc.). Returns `Vec<String>` / `Result<PathBuf>`.

### `sleep.rs`

`fn hibernate(minutes: u32) -> Result<()>` — `Command::new("rtcwake").args(["-m","mem","-s",&seconds.to_string()]).status()`.

### `main.rs`

Reads config from env (via `dotenvy::dotenv()` + `std::env::var`).
Main loop: same structure as Python. Event loop uses `nix::poll::poll` on the touch fd
with 1-second timeout for the sleep countdown. Signal handling: `nix::sys::signal` or
the `signal-hook` crate for SIGTERM/SIGINT to clean up and restart xochitl.

---

## CI — `.github/workflows/ci.yml`

```yaml
steps:
  - uses: actions/checkout@v4
  - uses: dtolnay/rust-toolchain@stable
    with:
      targets: armv7-unknown-linux-musleabihf
  - uses: Swatinem/rust-cache@v2    # cache target/ between runs
  - name: Test (native)
    run: cargo test
  - name: Lint
    run: cargo clippy -- -D warnings
  - name: Format check
    run: cargo fmt --check
  - name: Cross-compile
    run: |
      cargo install cross --locked
      cross build --release --target armv7-unknown-linux-musleabihf
  - name: Check binary size
    run: ls -lh target/armv7-unknown-linux-musleabihf/release/rmjcd
```

---

## `deploy.sh` after conversion

```bash
cross build --release --target armv7-unknown-linux-musleabihf
scp target/armv7-unknown-linux-musleabihf/release/rmjcd root@${HOST}:/usr/local/bin/rmjcd
ssh root@${HOST} "chmod +x /usr/local/bin/rmjcd"
# Copy .env if present
[[ -f .env ]] && scp .env root@${HOST}:/home/root/.rmjcd.env
echo "Done. Run: source ~/.rmjcd.env && rmjcd"
```

No pip3, no source rsync.

---

## Font asset

Download DejaVu Sans from dejavu-fonts.org (Bitstream Vera license — permissive, allows
embedding). Place at `assets/DejaVuSans.ttf`. Add a `LICENSE-DejaVu` file noting the
embedded font and its license terms. Size: ~760 KB, adds to binary after compression.

---

## Tests

Unit tests inside each module:

| Module | What to test |
|---|---|
| `display` | `to_rgb565` output for white/black/mid pixels; `fit_image` output dimensions |
| `input` | `drain()` with crafted byte slices; tracking_id transitions; coordinate scaling |
| `ui` | `handle_tap` for each button/outside/dropdown; re-layout after open/close |
| `jottacloud` | extension filter; `rclone` command construction (mock `Command`) |
| `sleep` | `rtcwake` command construction |

For `jottacloud` and `sleep`, use a testable abstraction (pass a `CommandRunner` trait or
just test the command-building logic separately from execution).

---

## Verification

1. `cargo test` passes natively on CI.
2. `cross build --release --target armv7-unknown-linux-musleabihf` succeeds, binary ≤ 15 MB.
3. `cargo clippy -- -D warnings` clean.
4. On device: `scp`-ed binary runs, image appears, touch opens popup, hibernate works.

---

## Effort estimate

| Task | Effort |
|---|---|
| Cargo.toml + cross-compile setup + CI | Small |
| `display.rs` (socket + mmap + RGB565) | Small–Medium |
| `input.rs` (evdev) | Small |
| `ui.rs` (imageproc + font rendering) | Medium — most of the new work |
| `jottacloud.rs`, `sleep.rs`, `main.rs` | Small |
| Font asset + license | Trivial |
| Tests + README/CONTRIBUTING update | Small |
| **Total** | **~1–2 focused sessions** |
