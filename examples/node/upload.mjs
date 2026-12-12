/**
 * Upload a file to Open Drive from your own site/server, then print
 * a public share link for it. The whole integration is the marked
 * block below — everything else is argument/env plumbing.
 *
 * Run it (see README.md in this folder for the full setup):
 *
 *   OPEN_DRIVE_URL=https://drive.example.com \
 *   OPEN_DRIVE_API_KEY=<key from Settings> \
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

// In your own project this is `from '@aaboudeif/open-drive'` (see
// sdks/node/README.md for install routes). Inside this repo the
// example imports the built SDK by relative path, so it runs
// without publishing: build it first with
// `cd sdks/node && npm install && npm run build`.
import { OpenDriveClient, OpenDriveError } from '../../sdks/node/dist/index.js';

const baseUrl = process.env.OPEN_DRIVE_URL;
const apiKey = process.env.OPEN_DRIVE_API_KEY;
if (!baseUrl || !apiKey) {
  console.error(
    'Set OPEN_DRIVE_URL (e.g. https://drive.example.com) and ' +
      'OPEN_DRIVE_API_KEY (Settings → API keys) first. See README.md.',
  );
  process.exit(1);
}

// Use the file given on the command line, or make a sample one.
let filePath = process.argv[2];
if (!filePath) {
  const dir = await mkdtemp(join(tmpdir(), 'open-drive-example-'));
  filePath = join(dir, 'hello-open-drive.txt');
  await writeFile(filePath, 'Hello from the Open Drive Node example!\n');
  console.log(`No file given — uploading a sample: ${filePath}`);
}

try {
  // ---- the integration, in ~10 lines -------------------------------
  const drive = new OpenDriveClient({ baseUrl, apiKey });

  // Resumable upload (tus): safe for large files and flaky networks.
  const { fileId, name, size } = await drive.uploadFile(filePath, {
    onProgress: ({ loaded, total }) =>
      console.log(`  uploaded ${loaded}/${total} bytes`),
  });
  console.log(`Uploaded ${name} (${size} bytes), file id: ${fileId}`);

  // A viewer share link anyone with the URL can open.
  const share = await drive.createShareLink({ fileId });
  console.log(`Share link: ${share.url}`);
  // ------------------------------------------------------------------
} catch (error) {
  if (error instanceof OpenDriveError) {
    // Stable code + HTTP status + request id for the server log.
    console.error(
      `Open Drive error ${error.status} ${error.code}: ${error.message}` +
        (error.requestId ? ` (request ${error.requestId})` : ''),
    );
  } else {
    console.error(error);
  }
  process.exit(1);
}
