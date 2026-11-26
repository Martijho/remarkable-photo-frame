# rmjcd — reMarkable 2 Jottacloud Slideshow

A small Python app that runs on a [reMarkable 2](https://remarkable.com) tablet.
It picks a random image from a Jottacloud folder, displays it fullscreen on the e-ink screen,
then hibernates for a configurable number of minutes before waking and showing the next one.

```
Jottacloud folder → random image → reMarkable 2 (fullscreen) → sleep N min → repeat
```

## Requirements

### On the reMarkable 2

| Dependency | How to install |
|---|---|
| Python 3 | Built-in on firmware 3.x |
| Pillow | `pip3 install Pillow` or via [Toltec](https://toltec-dev.org) |
| rclone | Download ARM binary from [rclone.org/downloads](https://rclone.org/downloads/) |
| rm2fb server | Install via Toltec: `opkg install rm2fb` |

### On your computer (dev / CI)

```
pip install -e ".[dev]"
```

## Setup

### 1. Configure rclone on the reMarkable

SSH into the device (`ssh root@10.11.99.1`) and run:

```bash
rclone config
# Choose: New remote → name it "jotta" → storage type: Jottacloud
# Follow the prompts; it will ask you for a Personal Login Token
# (generate one at jottacloud.com → Account → Security → Personal login tokens)
```

### 2. Configure the app

Copy `.env.example` to `.env` on the device and fill in your values:

```bash
JOTTA_REMOTE=jotta
JOTTA_FOLDER=Backup/Photos/Slideshow   # path inside your Jottacloud
SLEEP_MINUTES=10
```

## Running

Deploy and run with the helper script from your computer:

```bash
./deploy.sh
ssh root@10.11.99.1 "cd /home/root/rmjcd && source .env && python3 -m rmjcd.main"
```

Or manually on the device:

```bash
cd /home/root/rmjcd
source .env
python3 -m rmjcd.main
```

The app will:
1. List images in your Jottacloud folder via rclone
2. Pick one at random and download it
3. Stop xochitl (the reMarkable UI)
4. Display the image fullscreen
5. Hibernate for `SLEEP_MINUTES` minutes via `rtcwake`
6. Wake up and repeat

Press **Ctrl+C** or send SIGTERM to exit cleanly — xochitl will be restarted automatically.

## How display works

The reMarkable 2 does not expose a standard `/dev/fb0` framebuffer.
Instead it uses a software-driven e-ink controller (SWTCON) exposed through
the **qtfb** Unix socket at `/tmp/qtfb.sock`.

The app connects to that socket, receives a shared-memory key, writes
1404×1872 RGB565 pixel data, then sends an UPDATE message to trigger a screen refresh.
This approach is stable across firmware updates (unlike older address-based hooks).

## Development

```bash
uv sync --group dev          # install all deps into .venv (uses uv.lock)
uv run pytest tests/ -v      # run tests (no device needed)
uv run ruff check src/ tests/ # lint
```

Tests mock all subprocess calls and the display socket, so they run anywhere.

## CI

GitHub Actions runs lint + tests on Python 3.9, 3.11, and 3.12 on every push and PR.
See [`.github/workflows/ci.yml`](.github/workflows/ci.yml).
