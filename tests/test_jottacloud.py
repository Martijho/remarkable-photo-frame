import subprocess
from unittest.mock import MagicMock, patch

import pytest

from rmjcd.jottacloud import download_image, list_images


def _mock_run(stdout: str):
    result = MagicMock()
    result.stdout = stdout
    result.returncode = 0
    return result


def test_list_images_filters_by_extension():
    with patch("rmjcd.jottacloud.subprocess.run") as mock_run:
        mock_run.return_value = _mock_run("photo.jpg\ndoc.pdf\nimage.PNG\nnotes.txt\n")
        images = list_images("jotta", "Photos")
    assert set(images) == {"photo.jpg", "image.PNG"}


def test_list_images_empty_folder():
    with patch("rmjcd.jottacloud.subprocess.run") as mock_run:
        mock_run.return_value = _mock_run("")
        images = list_images("jotta", "EmptyFolder")
    assert images == []


def test_list_images_calls_rclone_lsf():
    with patch("rmjcd.jottacloud.subprocess.run") as mock_run:
        mock_run.return_value = _mock_run("a.jpg\n")
        list_images("myjotta", "My/Folder")
    args = mock_run.call_args[0][0]
    assert args[0] == "rclone"
    assert args[1] == "lsf"
    assert "myjotta:My/Folder" in args


def test_download_image_calls_rclone_copy(tmp_path):
    with patch("rmjcd.jottacloud.subprocess.run") as mock_run:
        mock_run.return_value = MagicMock(returncode=0)
        result = download_image("jotta", "Photos", "sunset.jpg", str(tmp_path))
    args = mock_run.call_args[0][0]
    assert args[0] == "rclone"
    assert args[1] == "copy"
    assert "jotta:Photos/sunset.jpg" in args
    assert str(tmp_path) in args
    assert result.endswith("sunset.jpg")


def test_download_image_propagates_error():
    with patch("rmjcd.jottacloud.subprocess.run") as mock_run:
        mock_run.side_effect = subprocess.CalledProcessError(1, "rclone")
        with pytest.raises(subprocess.CalledProcessError):
            download_image("jotta", "Photos", "fail.jpg", "/tmp/rmjcd")
