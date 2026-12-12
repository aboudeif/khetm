/**
 * Upload a file to Khetm from your own site/server, then print
 * a public share link for it. The whole integration is the marked
 * block below — everything else is argument/env plumbing.
 *
 * Run it (see README.md in this folder for the full setup):
 *
 *   KHETM_URL=https://khetm.example.com \
 *   KHETM_API_KEY=<key from Settings> \
 *   node upload.mjs [path/to/file]
 *
 * With no file argument it uploads a small sample text file.
 * The API key needs the `files:write` (or `uploads:create`) and
 * `shares:create` scopes. Never expose the key to a browser —
 * for browser uploads, mint a token instead (createUploadToken).
 */
import { mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// In your own project this is `from 'khetm'` (see
// sdks/node/README.md for install routes). Inside this repo the
// example imports the built SDK by relative path, so it runs
// without publishing: build it first with
// `cd sdks/node && npm install && npm run build`.
import { KhetmClient, KhetmError } from '../../sdks/node/dist/index.js';

// KHETM_* is the current name; OPEN_DRIVE_* is honoured as a
// legacy fallback for setups created before the rename.
const baseUrl = process.env.KHETM_URL || process.env.OPEN_DRIVE_URL;
const apiKey = process.env.KHETM_API_KEY || process.env.OPEN_DRIVE_API_KEY;
if (!baseUrl || !apiKey) {
  console.error(
    'Set KHETM_URL (e.g. https://khetm.example.com) and ' +
      'KHETM_API_KEY (Settings → API keys) first. See README.md.',
  );
  process.exit(1);
}

// Use the file given on the command line, or make a sample one.
let filePath = process.argv[2];
if (!filePath) {
  const dir = await mkdtemp(join(tmpdir(), 'khetm-example-'));
  filePath = join(dir, 'hello-khetm.txt');
  await writeFile(filePath, 'Hello from the Khetm Node example!\n');
  console.log(`No file given — uploading a sample: ${filePath}`);
}

try {
  // ---- the integration, in ~10 lines -------------------------------
  const khetm = new KhetmClient({ baseUrl, apiKey });

  // Resumable upload (tus): safe for large files and flaky networks.
  const { fileId, name, size } = await khetm.uploadFile(filePath, {
    onProgress: ({ loaded, total }) =>
      console.log(`  uploaded ${loaded}/${total} bytes`),
  });
  console.log(`Uploaded ${name} (${size} bytes), file id: ${fileId}`);

  // A viewer share link anyone with the URL can open.
  const share = await khetm.createShareLink({ fileId });
  console.log(`Share link: ${share.url}`);
  // ------------------------------------------------------------------
} catch (error) {
  if (error instanceof KhetmError) {
    // Stable code + HTTP status + request id for the server log.
    console.error(
      `Khetm error ${error.status} ${error.code}: ${error.message}` +
        (error.requestId ? ` (request ${error.requestId})` : ''),
    );
  } else {
    console.error(error);
  }
  process.exit(1);
}
