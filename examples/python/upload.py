#!/usr/bin/env python3
"""Upload a file to Khetm from your site's backend, then share it.

The whole integration is the marked block in ``main()`` — about ten
lines. Everything else is just reading configuration from the
environment so no URL or API key is hardcoded.

Setup (see README.md in this folder for details):

    export KHETM_URL="https://khetm.example.com"
    export KHETM_API_KEY="<api key with files:write + shares:create>"
    PYTHONPATH=sdks/python python3 examples/python/upload.py report.pdf

With no file argument a small sample file is uploaded instead.
Optionally set KHETM_FOLDER_ID to upload into a specific folder
instead of the root.
"""

import os
import sys
import tempfile
from pathlib import Path

from khetm import KhetmClient, KhetmError

EXIT_OK = 0
EXIT_ERROR = 1
EXIT_USAGE = 2

SAMPLE_NAME = "khetm-sample.txt"
SAMPLE_CONTENT = "Hello from the Khetm Python example.\n"


def sample_file() -> Path:
    """A throwaway sample file, used when no path argument is given."""
    path = Path(tempfile.gettempdir()) / SAMPLE_NAME
    path.write_text(SAMPLE_CONTENT, encoding="utf-8")
    return path


def main(argv: list) -> int:
    # KHETM_* is the current name; OPEN_DRIVE_* is honoured as a
    # legacy fallback for setups created before the rename.
    base_url = os.environ.get("KHETM_URL") or os.environ.get("OPEN_DRIVE_URL")
    api_key = os.environ.get("KHETM_API_KEY") or os.environ.get("OPEN_DRIVE_API_KEY")
    if not base_url or not api_key:
        print(
            "Set KHETM_URL and KHETM_API_KEY first "
            "(see examples/python/README.md).",
            file=sys.stderr,
        )
        return EXIT_USAGE
    folder_id = (
        os.environ.get("KHETM_FOLDER_ID")
        or os.environ.get("OPEN_DRIVE_FOLDER_ID")
        or None
    )
    file_path = Path(argv[1]) if len(argv) > 1 else sample_file()
    if not file_path.is_file():
        print(f"No such file: {file_path}", file=sys.stderr)
        return EXIT_USAGE

    try:
        # --- The integration: upload a file, get a share link. ---
        client = KhetmClient(base_url, api_key)
        # Resumable tus upload (any size); waits until the server
        # finished processing and the durable file id exists.
        result = client.upload_file(
            file_path,
            parent_id=folder_id,
            progress=lambda loaded, total: print(
                f"\rUploaded {loaded}/{total} bytes", end="", flush=True
            ),
        )
        print()  # finish the progress line
        # A public viewer link for the uploaded file.
        link = client.create_share_link(file_id=result.file_id, role="viewer")
        print(f"File id:    {result.file_id}")
        print(f"Share link: {link.url}")
        # --- End of the integration. ---
    except KhetmError as error:
        print(f"Khetm error: {error}", file=sys.stderr)
        return EXIT_ERROR
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main(sys.argv))
