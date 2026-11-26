# Contributing

## Development setup

```bash
git clone <repo>
cd rmjcd
uv sync --group dev
```

This creates a `.venv` and installs all dependencies (including dev tools) locked to `uv.lock`.

## Running tests

```bash
uv run pytest tests/ -v
```

All tests mock external dependencies (rclone, rtcwake, qtfb socket) so no device or Jottacloud account is needed.

## Linting

```bash
uv run ruff check src/ tests/
```

Fix issues automatically:

```bash
uv run ruff check --fix src/ tests/
```

## Project structure

```
src/rmjcd/
  main.py        — entry point and main loop
  display.py     — reMarkable 2 screen via qtfb socket
  input.py       — raw Linux touch event reader
  ui.py          — popup overlay UI (PIL)
  jottacloud.py  — rclone wrapper for Jottacloud
  sleep.py       — rtcwake hibernate/wake wrapper
tests/           — unit tests (all mocked)
deploy.sh        — rsync helper to push to device
.env.example     — config template
```

## Submitting changes

1. Fork the repo and create a branch
2. Make your changes with tests
3. Ensure `uv run pytest` and `uv run ruff check` both pass
4. Open a pull request

## Updating dependencies

```bash
uv add <package>          # add a runtime dep
uv add --group dev <pkg>  # add a dev dep
uv lock                   # regenerate uv.lock
```

Commit `uv.lock` alongside any dependency changes.

## On-device testing

Deploy to a reMarkable 2:

```bash
./deploy.sh
```

Then SSH in and run with verbose logging:

```bash
ssh root@10.11.99.1
cd /home/root/rmjcd && source .env
PYTHONUNBUFFERED=1 python3 -m rmjcd.main
```
