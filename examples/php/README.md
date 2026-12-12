# PHP example — upload a file from your site

Upload a file to your Open Drive server and print a public share link
for it, using the [PHP SDK](../../sdks/php). The core flow is the three
lines marked in [`upload.php`](upload.php): create the client, upload
(resumable, via tus), create the share link.

## Prerequisites

- PHP ≥ 8.1 with the `curl` and `json` extensions
  (`php -m | grep -E 'curl|json'`).
- A running Open Drive server you can reach over HTTP(S).
- An API key for that server (create one in Open Drive's settings)
  with these scopes:
  - `files:write` (or `uploads:create`) — for the upload;
  - `shares:create` — for the share link.

Keep the key server-side only: never ship it to a browser. For uploads
from a web page, mint a short-lived token with the SDK's
`createUploadToken()` and use the JS SDK (`sdk/open-drive-sdk.js`).

## Run

From this folder:

```bash
export OPEN_DRIVE_URL=https://drive.example.com   # your server origin
export OPEN_DRIVE_API_KEY=odk_...                 # your API key

php upload.php                 # uploads the bundled sample.txt
php upload.php /path/to/report.pdf
```

No Composer install is needed for the example: `upload.php` registers a
tiny autoloader pointing at `../../sdks/php/src`. In your own project,
install the SDK with Composer instead (see
[`sdks/php/README.md`](../../sdks/php/README.md)) and require
`vendor/autoload.php`.

## Expected output

```text
Uploaded sample.txt (173 bytes)
File ID:    0192f0c2-...
Share link: https://drive.example.com/s/...
```

The share link is a public viewer link: anyone who has it can open the
file. To password-protect it or make it expire, pass `password` /
`expires_at` (epoch milliseconds) to `createShareLink()` — see the SDK
README for all options.

If something is wrong (missing env vars, bad key, missing scope, server
unreachable), the script prints the server's error code and exits
non-zero, e.g.:

```text
Open Drive error [unauthorized, HTTP 401]: unauthorized
```
