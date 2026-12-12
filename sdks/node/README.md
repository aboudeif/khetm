# Khetm (Node.js / TypeScript)

Typed server-to-server client for a self-hosted
[Khetm](https://github.com/aboudeif/khetm) server:
list, upload (resumable, via tus), download, share links, search,
and minting short-lived upload tokens for browser embedding.

- **Zero runtime dependencies** — built-in `fetch`, Node **>= 18**.
- Auth is an API key (`X-API-Key` header), created in the server's
  Settings. The key is only ever sent to the `baseUrl` you configure
  and is never logged.
- Version **0.1.0**. SDK versions start at 0.1.0 and are versioned
  independently of the server (currently 0.2.0).
  **Not published to npm yet** — registry publishing is prepared
  (the npm package name will be `khetm`), but until it is
  actually published, install from the repository (below);
  `npm install khetm` does not work yet.

> Building for the browser instead? Do not put an API key in a web
> page. Mint a short-lived token on your server with
> `createUploadToken()` and hand it to the browser SDK in
> [`../../sdk/khetm-sdk.js`](../../sdk/khetm-sdk.js).

## Install (from the repository)

npm cannot install a package from a subdirectory of a git repository
(`npm install github:aboudeif/khetm` would look for a
`package.json` at the repo root, which is the Rust server — there
isn't one), so use one of these two routes:

**Clone + local path** (the `prepare` script compiles the TypeScript
on install; the compiled `dist/` is not committed to the repo):

```sh
git clone https://github.com/aboudeif/khetm.git
cd your-project
npm install /path/to/khetm/sdks/node
```

**Tarball** (handy for vendoring or CI artifacts):

```sh
cd khetm/sdks/node
npm install        # dev dependencies, needed to build
npm pack           # produces khetm-0.1.0.tgz
cd your-project
npm install /path/to/khetm-0.1.0.tgz
```

## Quickstart

```ts
import { KhetmClient } from 'khetm';

const khetm = new KhetmClient({
  baseUrl: process.env.KHETM_URL,      // e.g. https://khetm.example.com
  apiKey: process.env.KHETM_API_KEY,   // from Settings → API keys
});

const { fileId } = await khetm.uploadFile('./report.pdf');
const share = await khetm.createShareLink({ fileId }); // viewer link
console.log(share.url); // shown once — store it
```

A runnable version of this lives in
[`../../examples/node`](../../examples/node).

## Methods and required API-key scopes

Create the key in Settings with only the scopes your code needs.

| Method | What it does | Scope |
| --- | --- | --- |
| `me()` | The user the key belongs to | any authenticated key |
| `storageUsage()` | Used bytes, quota cap, per-category sums | `files:read` |
| `list({ parentId, category, sort, order, pageSize, pageToken })` | One cursor page of a folder (root when `parentId` omitted) → `{ items, nextPageToken }` | `files:read` |
| `getNode(id)` | One file or folder | `files:read` |
| `createFolder(name, parentId?)` | Create a folder | `files:write` |
| `uploadFile(source, { name, parentId, onProgress })` | Resumable tus upload → `{ fileId, uploadId, name, size }` | `uploads:create` or `files:write` |
| `uploadSmall(source, { name, parentId })` | One-shot multipart upload for small files → the file node | `files:write` |
| `download(id)` | File bytes as `Uint8Array` (a folder id returns a ZIP) | `files:read` |
| `downloadToFile(id, path)` | Stream a download to disk | `files:read` |
| `createShareLink({ fileId \| folderId, role, password, expiresAt, downloadLimit, label, hideDownload })` | Public share link (`role` defaults to `viewer`) | `shares:create` |
| `deleteNode(id)` | Move a file/folder to the trash | `files:write` |
| `search(query, { parentId, kind, sort, order, pageSize, pageToken })` | Name + content search → `{ items, nextPageToken }` | `files:read` |
| `createUploadToken({ folderId, operations, lifetimeSecs })` | Short-lived token for the browser SDK | `uploads:create` or `files:write` |

Returned DTOs (`FileNode`, `FolderNode`, `ShareLink`, …) keep the
server's field names exactly (`size_bytes`, `created_at`, … epoch
milliseconds); method options are camelCase.

### Upload sources

`uploadFile` / `uploadSmall` accept:

- a **file path** (string) — read from disk in chunks; use this for
  large files,
- `Uint8Array` / `Buffer` / `ArrayBuffer`,
- a `Blob` / `File`,
- an async iterable of byte chunks (e.g. a Node `Readable`) —
  buffered in memory first, because tus resume needs a known length
  and random access.

`uploadFile` is resumable: if a chunk's offset mismatches (409) it
re-reads the server offset with HEAD and continues from there, then
polls until the server finishes processing (defaults: 8 MiB chunks,
1 s poll interval, 5 min poll timeout — all overridable per call).
One exception: a **zero-byte** file goes through the multipart
endpoint instead, because the server's tus implementation never
finalizes a zero-length session; the result's `uploadId` is `null`
in that case (and that path needs `files:write`).

## Errors

Every method rejects with `KhetmError`:

```ts
import { KhetmError } from 'khetm';

try {
  await khetm.getNode(id);
} catch (error) {
  if (error instanceof KhetmError) {
    console.error(error.status, error.code, error.requestId);
    // e.g. 404 'not_found' req-…  ·  429 'rate_limited' (see error.retryAfterSecs)
    //      400 'validation_failed' (see error.details)  ·  0 'network_error'
  }
  throw error;
}
```

`code` is the server's stable error code — branch on it, not on the
message. `status` is the HTTP status, or `0` when no HTTP error
applies (client-side validation, network failure, upload
failed/timed out). `requestId` matches the server's `X-Request-Id`
for log correlation.

## Browser embedding

```ts
// On your server (API key stays here):
const { token } = await khetm.createUploadToken({ folderId });
// Send `token` to the page; the browser SDK uploads with it:
```

```html
<script type="module">
  import { createUploader } from './khetm-sdk.js'; // ../../sdk/
  const uploader = createUploader({ token, baseUrl: 'https://khetm.example.com' });
  uploader.on('complete', ({ fileId }) => console.log(fileId));
  await uploader.upload(fileInput.files[0]);
</script>
```

## Versioning

SDK versions start at 0.1.0 and are independent of the server
version (server 0.2.0 at the time of writing) — a version bump
here means the client changed, not necessarily the server.
Registry publishing is prepared under the npm name `khetm`,
but the package is not published yet; until it is, install from
the repository and pin the commit you install from.

## Development

```sh
npm install   # typescript + @types/node (dev only)
npm test      # builds, then runs the mock-server test suite
npm run build # tsc → dist/ (gitignored; `prepare` builds on install)
```
