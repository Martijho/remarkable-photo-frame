# Contributing

## Development setup

```bash
git clone <repo>
cd rmjcd
rustup target add armv7-unknown-linux-musleabihf
cargo test
```

## Tests and linting

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo clippy --features desktop --all-targets -- -D warnings
cargo fmt --check
```

Unit tests live in `#[cfg(test)]` blocks in each module and cover the pure
logic (qtfb message layouts, popup navigation and hit-testing, image fitting,
RGB565, rclone output parsing, the state file), so no device or cloud account
is needed.

To look at the popup after layout changes, render it to PNGs:

```bash
RMJCD_SNAPSHOT_DIR=/tmp/snap cargo test snapshot -- --ignored   # popup + dithering PNGs
```

## Building

```bash
cargo build --release --target armv7-unknown-linux-musleabihf   # tablet
cargo run --features desktop                                     # PC window
```

## Project structure

```
src/
  main.rs        — entry point, settings, main loop
  display.rs     — Screen trait, image fitting, qtfb screen (tablet)
  qtfb.rs        — AppLoad qtfb wire format
  desktop.rs     — PC window screen (--features desktop)
  ui.rs          — popup: options, source picker, folder browser
  rclone.rs      — remotes, folders and images via rclone
  loader.rs      — picks the next image, prefetches it in the background
  schedule.rs    — when the photo changes: interval, quiet hours, local time
  eink.rs        — grayscale, contrast and dithering for the e-ink panel
  state.rs       — choices saved across restarts
  sleep.rs       — suspend + RTC wake alarm via sysfs
appload/         — AppLoad manifest and icon
testdata/        — test images (EXIF-rotated JPEG)
assets/          — embedded font and its license
deploy.sh        — build and install on the tablet
.env.example     — default settings template
```

## Submitting changes

1. Fork the repo and create a branch
2. Make your changes with tests
3. Ensure tests, clippy (both builds) and `cargo fmt --check` pass
4. Open a pull request
