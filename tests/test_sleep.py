import subprocess
from unittest.mock import patch

from rmjcd.sleep import hibernate


def test_hibernate_calls_rtcwake():
    with patch("rmjcd.sleep.subprocess.run") as mock_run:
        hibernate(10)
    mock_run.assert_called_once_with(
        ["rtcwake", "-m", "mem", "-s", "600"], check=True
    )


def test_hibernate_converts_minutes_to_seconds():
    with patch("rmjcd.sleep.subprocess.run") as mock_run:
        hibernate(5)
    args = mock_run.call_args[0][0]
    assert args[-1] == "300"


def test_hibernate_propagates_error():
    with patch("rmjcd.sleep.subprocess.run") as mock_run:
        mock_run.side_effect = subprocess.CalledProcessError(1, "rtcwake")
        import pytest
        with pytest.raises(subprocess.CalledProcessError):
            hibernate(1)
