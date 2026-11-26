# Contributing

## Development setup

```bash
git clone <repo>
cd rmjcd
pip install -e ".[dev]"
```

## Running tests

```bash
pytest tests/ -v
```

All tests mock external dependencies (rclone, rtcwake, qtfb socket) so no device or Jottacloud account is needed.

## Linting

```bash
ruff check src/ tests/
```

Fix issues automatically:

```bash
ruff check --fix src/ tests/
```

## Project structure

```
src/rmjcd/
  main.py        — entry point and main loop
  display.py     — reMarkable 2 screen via qtfb socket
  jottacloud.py  — rclone wrapper for Jottacloud
  sleep.py       — rtcwake hibernate/wake wrapper
tests/           — unit tests (all mocked)
deploy.sh        — rsync helper to push to device
.env.example     — config template
```

## Submitting changes

1. Fork the repo and create a branch
2. Make your changes with tests
3. Ensure `pytest` and `ruff check` both pass
4. Open a pull request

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
