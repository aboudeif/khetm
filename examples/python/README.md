# Python example — upload a file, get a share link

[`upload.py`](upload.py) uploads one file to an Open Drive server from
your backend and prints a public share link for it. The actual
integration is about ten lines; the rest is environment configuration.

## Prerequisites

- Python 3.10 or newer (standard library only — nothing to install).
- A running Open Drive server you can reach.
- An API key for that server with the **`files:write`** and
  **`shares:create`** scopes (`files:write` covers the tus upload;
  `uploads:create` would too, but the share link needs
  `shares:create`). Create the key in the Open Drive web UI under
  account/API-key settings.

## Run

From the repository root:

```bash
export OPEN_DRIVE_URL="https://drive.example.com"   # your server
export OPEN_DRIVE_API_KEY="<your api key>"

# Upload a real file:
PYTHONPATH=sdks/python python3 examples/python/upload.py report.pdf

# …or run with no argument to upload a small sample file:
PYTHONPATH=sdks/python python3 examples/python/upload.py
```

`PYTHONPATH=sdks/python` makes the in-repo SDK importable without
installing it. If you prefer, install it once instead
(`pip install ./sdks/python`) and drop the `PYTHONPATH=` prefix.

Optional: set `OPEN_DRIVE_FOLDER_ID` to a folder id to upload into
that folder instead of the root.

## Expected output

```text
Uploaded 48213/48213 bytes
File id:    0193f2c4-…
Share link: https://drive.example.com/s/<token>
```

The share link is a viewer link anyone with the URL can open. The
file id is the durable id you can store in your own database (for
example to download the file later with `client.download(file_id)`).

## Notes

- The API key stays on your server: it is read from the environment,
  never hardcoded, and never sent to a browser. To let *browsers*
  upload directly, mint a short-lived token with
  `client.create_upload_token(folder_id)` and hand that to the
  browser SDK (`sdk/open-drive-sdk.js`) instead.
- Uploads are resumable (tus): if the connection drops mid-chunk, the
  SDK resyncs with the server offset and continues.
- Errors print the server's error code and request id and exit
  non-zero, e.g. `Open Drive error: Open Drive error 403 (forbidden): …`
  usually means the key is missing a scope.
