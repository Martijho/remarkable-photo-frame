# rmjcd — reMarkable 2 cloud photo slideshow

An app for the [reMarkable 2](https://remarkable.com) that turns the tablet into
a photo frame: it shows a random photo from a cloud folder fullscreen and
changes it once a day (or more often, if you like), keeping the tablet asleep in between.

```
rclone remote folder → random photo → e-ink processing → fullscreen → sleep until the next change → repeat
```

Any storage [rclone](https://rclone.org) supports works as a source:
Jottacloud, Google Drive, OneDrive, Dropbox, … The app is a single static Rust
binary (no Python or other runtime needed on the tablet). It runs as an
[AppLoad](https://github.com/asivery/rm-appload) app, or in a window on your
PC for trying it out.

Tested on a reMarkable 2 with OS **3.29.1.0**.

- [How the app works](#how-the-app-works)
- [Setup guide](#setup-guide) — everything needed on a fresh tablet
- [Day to day](#day-to-day) — reboots, OS updates, app updates, logs
- [Troubleshooting](#troubleshooting)
- [Configuration](#configuration)
- [Run it on your PC](#run-it-on-your-pc) / [Development](#development)

---

## How the app works

### Using it

| Tap | Does |
|---|---|
| **Right edge** (rightmost 10% of the screen) | Next photo |
| **Left edge** (leftmost 10%) | Previous photo (the last 20 are remembered) |
| **Anywhere else** | Opens **Options** |

In **Options**:

- **Source** — tap to pick an rclone remote, then browse its folders and tap
  **Use this folder**. Jottacloud remotes are listed once per mountpoint
  (Archive, Sync, Shared).
- **Every** — how often the photo changes (15 minutes to 4 hours, or 1 day;
  default 1 day). Changes line up with the clock: hourly means 07:00, 08:00, …;
  daily means once a day when the quiet hours end (06:00 by default).
- **Next Image** / **Close App**.

Picking a photo by tapping doesn't move the schedule: with a daily change, a
new photo still comes at 06:00 the next morning.

Tap outside the popup to close it. Your choices are saved and kept across restarts.

### What happens behind the scenes

1. On start, the app lists the image files in the chosen folder (top level
   only; `.jpg`, `.jpeg`, `.png`, `.gif`, `.bmp`, `.webp` — no `.heic`) and
   downloads a random one with rclone.
   The tablet stands upright, so **portrait photos are preferred**: if the
   downloaded photo turns out to be landscape (read from its header, before
   the slow decode), it is passed over for another — up to 4 times — and
   remembered in `rmjcd.landscape`, so it isn't downloaded again just to be
   skipped. A landscape photo is shown only when no portrait one turns up.
2. The photo is prepared for the screen:
   - turned upright using the orientation the phone stored with it,
   - center-cropped to the screen's 3:4 portrait shape (a landscape photo
     shows its middle part; nothing is rotated), filling the whole screen,
   - converted to grayscale, contrast-stretched and Floyd–Steinberg dithered
     to the panel's ~16 gray levels, so skies and skin come out as fine grain
     instead of visible bands.
3. As soon as a photo is shown, the **next one is downloaded and prepared in
   the background**, so tapping *next* is instant. Downloaded files are deleted
   right after processing.
4. Once the next photo is prepared, the tablet suspends until the next
   change (via the kernel's RTC wake alarm), wakes up, shows the prepared
   photo straight away — without waiting for Wi-Fi to reconnect — and starts
   preparing the one after. Between changes the tablet is asleep with the
   photo on screen (e-ink keeps it without power), so a charge lasts long.
5. **Quiet hours** (default 00:00–06:00): no changes at night. The last photo
   of the evening stays up and the tablet sleeps until 06:00.
6. After you tap the screen, the app stays awake for 2 minutes so you can use
   it, then goes back to sleep.

The screen always responds to taps, even while something downloads. When you
are waiting for something (a photo or a folder listing), a **spinner circle**
shows in the top-right corner until the new photo replaces it.

If something fails (no network, empty folder, rclone error), the app retries
after 1 minute, then 2, 4, … up to once an hour, so a missing network doesn't
keep waking the tablet. If you asked for the photo (a tap), the error is shown
on screen; a scheduled change that fails just leaves the current photo up. Network calls give up after about
30 seconds instead of hanging.

### Files on the tablet

Everything lives in `/home/root/xovi/exthome/appload/rmjcd/`:

| File | What |
|---|---|
| `rmjcd` | The app |
| `external.manifest.json`, `icon.png` | Tell AppLoad how to show and start it |
| `.env` | Optional default settings (see [Configuration](#configuration)) |
| `rmjcd.state` | Source and interval picked in the app (wins over `.env`) |
| `rmjcd.log` | Log of the current run (`rmjcd.log.old`: the previous run) |
| `rmjcd.landscape` | Photos found to be landscape, so they're skipped (delete to forget) |
| `rmjcd-sleep.png` | The current photo, shown as xochitl's sleep screen while the app runs |

Credentials are not stored by the app; they live in rclone's config,
`/home/root/.config/rclone/rclone.conf`.

---

## Setup guide

What you need: the tablet, its USB cable, and a PC (Linux/macOS, or WSL on
Windows) with rclone and Rust installed.

These are community tools, not from reMarkable. They are "tethered": a plain
reboot always brings the tablet back to the stock software.

### 1. Connect to the tablet with SSH

1. On the tablet: **Settings → Help → Copyright and licenses**. At the
   bottom (*GPLv3 Compliance*) it shows the **root password** and the tablet's
   IP addresses.
2. Connect the tablet to the PC with USB. It shows up as a network device at
   `10.11.99.1`.
3. On the PC:
   ```sh
   ssh root@10.11.99.1          # enter the password from step 1
   ```
4. Optional, but saves typing the password every time (also for `deploy.sh`):
   ```sh
   ssh-copy-id root@10.11.99.1
   ```

Over Wi-Fi, use the Wi-Fi address from step 1 instead of `10.11.99.1`.
All commands below marked **(tablet)** are run in this SSH session.

> Keep the root password to yourself, and don't commit it to the repo.

### 2. Check the OS version

**Settings → General → About** shows the software version (e.g. `3.29.1.0`).
xovi and AppLoad have to support your version; step 5 checks that.

### 3. Install rclone on the tablet

The tablet's system folders are replaced by OS updates, so rclone goes in
`/home/root/bin`, which survives them. Use the **ARMv7** build — a build for
the wrong processor type crashes instantly.

On the PC:
```sh
curl -LO https://downloads.rclone.org/rclone-current-linux-arm-v7.zip
unzip rclone-current-linux-arm-v7.zip
ssh root@10.11.99.1 mkdir -p /home/root/bin
scp rclone-*-linux-arm-v7/rclone root@10.11.99.1:/home/root/bin/
```

**(tablet)**:
```sh
chmod +x ~/bin/rclone
rclone version            # should print the version
which -a rclone           # /home/root/bin/rclone should be first
```
If `rclone` isn't found, add `export PATH="$HOME/bin:$PATH"` to `~/.bashrc`
and log in again. The app looks in `/home/root/bin` first regardless.

### 4. Connect your cloud storage (rclone remotes)

Run `rclone config` **(tablet)** → `n` (new remote) → give it a name → pick
the storage type, then follow the prompts. Close the slideshow app while
doing this (see [Troubleshooting](#troubleshooting) for why).

**Jottacloud** (name it e.g. `jotta`):
- Choose the "standard" authentication and paste a **Personal Login Token**
  from jottacloud.com → Settings → Security.
- Jottacloud splits files into *mountpoints*. The app lists each one
  (Archive, Sync, Shared) as its own source. On the command line, pick one
  with a connection string:
  ```sh
  rclone lsd "jotta,mountpoint=Archive:"      # folders in Archive
  ```

**Google Drive** (name it e.g. `gdrive`) — the tablet has no browser, so the
login happens on the PC:
1. `client_id` / `client_secret`: leave empty for rclone's shared login (see
   the note below), or enter your own.
2. `scope`: **`2`** (`drive.readonly`; the app only reads).
3. `service_account_file`: empty. *Edit advanced config?* `n`.
4. *Use web browser to automatically authenticate?* **`n`**.
5. rclone prints a command like `rclone authorize "drive" "eyJ..."`. Run it
   **on the PC**, log in to Google in the browser that opens and allow access.
6. The PC prints a token `{...}`. Paste it at the tablet's `config_token>`
   prompt. (Don't share this token; it is the login to your Drive.)
7. *Shared Drive?* `n`. *Keep this remote?* `y`. Then `q`.
8. Test: `rclone lsd gdrive:`

> **Google Drive login is temporary.** rclone's shared Google client ID is
> being retired during 2026. When it stops working (the app shows an rclone
> auth error for gdrive), create your own: in console.cloud.google.com create
> a project, enable the **Google Drive API**, set up the OAuth consent screen
> (External, scope `drive.readonly`, add yourself as test user, then
> **publish** it so the login doesn't expire every 7 days), and create an
> **OAuth client ID** of type *Desktop app*. Then **(tablet)**:
> ```sh
> rclone config update gdrive client_id YOUR_ID client_secret YOUR_SECRET
> rclone config reconnect gdrive:     # same "rclone authorize" step on the PC
> ```

Other providers (OneDrive, Dropbox, …) work the same way as Google Drive.

### 5. Install xovi and AppLoad

AppLoad adds an app launcher to the reMarkable interface and provides the
display the app draws on. It runs inside **xovi**, and both are installed with
the **Vellum** package manager.

**(tablet)** — install Vellum (the second line runs the installer only if the
download matches the checksum published in Vellum's README):
```sh
cd /home/root
wget --no-check-certificate -O bootstrap.sh https://github.com/vellum-dev/vellum-cli/releases/latest/download/bootstrap.sh
echo "ae062f89dad4e3d5e6e44c1314293d966013a0d75a875e689503a5d005a61b53  bootstrap.sh" | sha256sum -c && bash bootstrap.sh
```

**(tablet)** — check compatibility and install AppLoad (this pulls in xovi):
```sh
vellum check-os 3.29.1.0          # your version from step 2
vellum add appload
ls ~/xovi                         # if missing: vellum add xovi
```

**(tablet)** — build xovi's lookup table (takes a few minutes) and start it:
```sh
~/xovi/rebuild_hashtable          # first time, and after every OS update
~/xovi/start                      # the reMarkable UI restarts with AppLoad
ls -l /tmp/qtfb.sock              # exists when AppLoad is running
```

**AppLoad** now shows up in the side menu of the reMarkable interface.

Optional — start xovi with the power button instead of SSH after a reboot
(press it three times quickly):
```sh
vellum add tripletap
```

### 6. Install the app (from the PC)

Install [Rust](https://rustup.rs) and the ARM target once, then deploy over USB
from this repo:
```sh
rustup target add armv7-unknown-linux-musleabihf
cp .env.example .env              # optional starting defaults, see Configuration
./deploy.sh                       # or: REMARKABLE_HOST=<wifi-ip> ./deploy.sh
```
This builds the binary (no ARM C toolchain needed — `rust-lld` links it) and
copies it with its manifest, icon and `.env` to
`/home/root/xovi/exthome/appload/rmjcd/`.

### 7. Start it

On the tablet, open **AppLoad** from the side menu and tap **Photo Slideshow**.
If it's not listed, reload AppLoad's app list. Tap the middle of the screen →
**Source** to pick your folder.

---

## Day to day

| Situation | What to do |
|---|---|
| **Tablet restarted** | AppLoad is gone from the menu (you may see the built-in *Imported files / Google Drive* page instead). Start xovi again: `~/xovi/start` **(tablet)**, or triple-press the power button if tripletap is installed. Then start the app from AppLoad. Settings and remotes are kept. |
| **reMarkable OS updated** | Check support first: `vellum check-os <new version>`. Then `vellum update && vellum upgrade`, `~/xovi/rebuild_hashtable`, `~/xovi/start`. rclone in `~/bin`, its config and the app survive updates. |
| **Updated the app code** | `./deploy.sh` from the PC (works while the app runs), then close and start the app again. |
| **Change source or interval** | In the app's Options popup. |
| **See what it's doing** | `tail -n 50 /home/root/xovi/exthome/appload/rmjcd/rmjcd.log` **(tablet)** |
| **Close the app** | Tap the middle → **Close App**. |

---

## Troubleshooting

Start with the log: `tail -n 50 /home/root/xovi/exthome/appload/rmjcd/rmjcd.log`.
Its second line shows which rclone the app uses.

**"rclone crashed (signal 11)"** — the app found a broken rclone (e.g. one for
the wrong processor). Install the ARMv7 build to `/home/root/bin` (setup step 3),
or point the app at a working one with `RCLONE_BIN` in `.env`.

**"Failed to create file system for "jotta…"** — run the same command
yourself to see the full error:
```sh
rclone lsf "jotta,mountpoint=Archive:YourFolder" --files-only | head -n 5
```
- `invalid_grant`, `token` or `401`: the login is no longer valid. Jottacloud
  gives out a new one-time key on every refresh; if `rclone config` saves the
  config file while the app is refreshing, the saved key is stale. Fix:
  `rclone config reconnect jotta:` with a new Personal Login Token. To avoid it,
  close the app before running `rclone config`.
- `dial tcp`, `lookup …` or `network is unreachable`: no network. Check the
  tablet's Wi-Fi; the app retries by itself.

**The reMarkable's own sleep screen replaces the photo** — the stock
software (xochitl) has its own idle timer, which counts only time the tablet
is awake, so after enough wake-ups it suspends the tablet itself and draws its
sleep screen. While the app runs, it bind-mounts the current photo over
xochitl's sleep image (`/usr/share/remarkable/suspended.png`; gone after a
reboot, removed when the app closes), so that sleep screen *is* the photo.
It also keeps the RTC wake alarm set for the next change, so the tablet still
wakes up for the next photo. Look for `Sleep screen now shows the photo.` in
`rmjcd.log`. If the sleep image lives elsewhere on your OS version, set
`SLEEP_SCREEN_PATH`. You can also turn auto-sleep off or up in the tablet's
Settings (the `xochitl.conf:` lines near the top of the log show the current
values).

**No network after the tablet has slept** (`lookup … i/o timeout` in the
log) — the rM2's Wi-Fi chip doesn't survive a suspend unless its driver is
unbound first. The app runs the system's own sleep hooks
(`/lib/systemd/system-sleep/sleep-wifi.sh`) around each suspend, as the stock
software does (look for `Sleep hook … ok` in the log). After waking it
waits up to a minute for Wi-Fi before calling rclone. To repair a dead Wi-Fi
by hand without rebooting:
`/lib/systemd/system-sleep/sleep-wifi.sh pre; /lib/systemd/system-sleep/sleep-wifi.sh post`.

**Photos change at the wrong hours** — the startup log line `Local time …`
shows what time the tablet thinks it is. If it's off, set `TZ` in `.env`
(see [Configuration](#configuration)) and redeploy.

**AppLoad isn't in the menu** — xovi isn't running (it stops on every reboot):
`~/xovi/start`.

**`vellum add …`: no such package** — search for the right name:
`vellum update && vellum search <word>`.

**Can't SSH in** — check the USB cable and that `10.11.99.1` answers
(`ping 10.11.99.1`); the password is under Settings → Help → Copyright and
licenses. Over Wi-Fi, use the Wi-Fi IP shown there.

---

## Configuration

Optional defaults in `.env` next to the binary (`./deploy.sh` copies yours from
the repo; see `.env.example`). Choices made in the app's popup are saved to
`rmjcd.state` and take precedence.

| Variable | Default | What |
|---|---|---|
| `JOTTA_REMOTE` | `jotta` | rclone remote to start with (any provider, e.g. `gdrive`, or `jotta,mountpoint=Archive`) |
| `JOTTA_FOLDER` | *(root)* | Folder inside that remote |
| `INTERVAL_MINUTES` | `1440` | Minutes between photo changes, aligned to the clock (`1440` = once a day) |
| `QUIET_HOURS` | `0-6` | Local hours with no changes (`22-7` wraps; `off` disables) |
| `TZ` | system | Time zone, e.g. `CET-1CEST,M3.5.0,M10.5.0/3` for Central Europe |
| `RCLONE_BIN` | `~/bin/rclone`, else `rclone` on PATH | rclone binary to use |
| `DITHER` | `on` | Dither to the panel's gray levels |
| `GRAY_LEVELS` | `16` | Gray levels to dither to |
| `AUTO_CONTRAST` | `on` | Stretch dull photos to full black–white |
| `SLEEP_SCREEN` | `on` | Show the current photo as xochitl's sleep screen |
| `SLEEP_SCREEN_PATH` | `/usr/share/remarkable/suspended.png` | xochitl's sleep image |

---

## Run it on your PC

The same app in a window — handy for trying sources and the menu. Clicks are
taps; there is no suspend, it just waits for the next change. Uses the rclone
installed on your PC and its remotes.

```sh
cargo run --features desktop
```

## Development

```sh
cargo test                                  # unit tests, no device needed
cargo clippy --all-targets -- -D warnings   # lint (also with --features desktop)
cargo fmt
RMJCD_SNAPSHOT_DIR=/tmp/snap cargo test snapshot -- --ignored   # PNGs of the popup, dithering, spinner
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the project structure.
