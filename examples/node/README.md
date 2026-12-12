# Example: upload a file from your site (Node.js)

Uploads a file to your Open Drive server from Node and prints a
public share link — the copy-paste starting point for integrating
Open Drive into your own site or backend. The integration itself is
about ten lines in [`upload.mjs`](upload.mjs); the SDK reference is
[`../../sdks/node/README.md`](../../sdks/node/README.md).

## Prerequisites

1. **A running Open Drive server** you can reach over HTTP(S),
   e.g. `https://drive.example.com`.
2. **An API key** from the server's **Settings → API keys**, with
   the scopes **`files:write`** (upload) and **`shares:create`**
   (share link). `uploads:create` can replace `files:write` if you
   only upload non-empty files. Keep the key on your server — never
   ship it to a browser (for browser uploads, mint a short-lived
   token with `createUploadToken()` and use
   [`../../sdk/open-drive-sdk.js`](../../sdk/open-drive-sdk.js)).
3. **Node.js >= 18** and the SDK built once (inside this repo the
   example imports `../../sdks/node/dist/index.js` directly):

   ```sh
   cd sdks/node && npm install && npm run build && cd ../..
   ```

## Run

From the repository root:

```sh
export OPEN_DRIVE_URL=https://drive.example.com
export OPEN_DRIVE_API_KEY=<your key>
node examples/node/upload.mjs path/to/report.pdf
```

No file handy? Omit the path and it uploads a small sample text
file instead:

```sh
node examples/node/upload.mjs
```

## Expected output

```text
  uploaded 1048576/5242880 bytes
  uploaded 2097152/5242880 bytes
  ...
Uploaded report.pdf (5242880 bytes), file id: <id>
Share link: https://drive.example.com/s/<token>
```

Open the share link in a browser to see the file. The link is a
`viewer` link with the server's default expiry; pass `role`,
`password`, `expiresAt`, or `downloadLimit` to `createShareLink()`
to change that (see the SDK README).

## Using it in your own project

Install the SDK (clone + local path, or tarball — it is not on npm
yet; see [`../../sdks/node/README.md`](../../sdks/node/README.md)),
change the import to:

```js
import { OpenDriveClient } from '@aaboudeif/open-drive';
```

and keep the rest as-is.
