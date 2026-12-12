/**
 * SDK tests against an in-process mock of the Open Drive API.
 * They assert the wire contract: paths, the X-API-Key header,
 * envelope unwrapping, error mapping, the tus create/chunk/poll
 * flow (including 409 → HEAD resume), multipart shape, and the
 * share/token request bodies. No real server is involved.
 */
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Readable } from 'node:stream';
import test from 'node:test';

import { OpenDriveClient, OpenDriveError } from '../dist/index.js';

const API_KEY = 'test-api-key-not-a-real-secret';
const REQUEST_ID = 'req-test-1';

function sendJson(res, status, body, headers = {}) {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    'Content-Type': 'application/json',
    'Content-Length': Buffer.byteLength(payload),
    'X-Request-Id': REQUEST_ID,
    ...headers,
  });
  res.end(payload);
}

function sendData(res, data, status = 200, meta = {}) {
  sendJson(res, status, { data, meta: { request_id: REQUEST_ID, ...meta } });
}

function sendError(res, status, code, message = code, extra = {}) {
  sendJson(res, status, {
    error: { code, message, request_id: REQUEST_ID, ...extra },
  });
}

/**
 * Start a mock server. `handler(record, res)` returns true when it
 * answered; otherwise a 404 envelope is sent. Every request is
 * recorded as { method, url, headers, body }.
 */
async function startMock(t, handler) {
  const requests = [];
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const record = {
      method: req.method,
      url: req.url,
      headers: req.headers,
      body: Buffer.concat(chunks),
    };
    requests.push(record);
    if (!(await handler(record, res))) {
      sendError(res, 404, 'not_found');
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  const { port } = server.address();
  return { baseUrl: `http://127.0.0.1:${port}`, requests };
}

function client(baseUrl, extra = {}) {
  return new OpenDriveClient({ baseUrl, apiKey: API_KEY, ...extra });
}

function assertApiKey(requests) {
  for (const request of requests) {
    assert.equal(request.headers['x-api-key'], API_KEY, request.url);
  }
}

test('me and storageUsage unwrap the envelope and send the API key', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    if (req.url === '/api/v1/me') {
      sendData(res, { user: { id: 'u1', email: 'a@example.com', display_name: 'A' } });
      return true;
    }
    if (req.url === '/api/v1/storage/usage') {
      sendData(res, {
        storage: { used_bytes: 10, total_bytes: 100, versions_bytes: 0 },
      });
      return true;
    }
    return false;
  });
  // A baseUrl already ending in /api/v1 (and a trailing slash) is
  // tolerated and must not double the prefix.
  const drive = client(`${baseUrl}/api/v1/`);
  const me = await drive.me();
  assert.equal(me.id, 'u1');
  const usage = await drive.storageUsage();
  assert.equal(usage.used_bytes, 10);
  assert.equal(usage.total_bytes, 100);
  assert.deepEqual(
    requests.map((r) => `${r.method} ${r.url}`),
    ['GET /api/v1/me', 'GET /api/v1/storage/usage'],
  );
  assertApiKey(requests);
});

test('list, getNode, createFolder, deleteNode, search hit the right paths', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    const url = new URL(req.url, 'http://mock');
    if (req.method === 'GET' && url.pathname === '/api/v1/nodes') {
      sendData(res, [{ id: 'f1', kind: 'file', name: 'a.txt' }], 200, {
        next_page_token: 'tok-2',
      });
      return true;
    }
    if (req.method === 'GET' && url.pathname === '/api/v1/nodes/f1') {
      sendData(res, { id: 'f1', kind: 'file', name: 'a.txt' });
      return true;
    }
    if (req.method === 'POST' && url.pathname === '/api/v1/folders') {
      sendData(res, { id: 'd1', kind: 'folder', name: 'Docs' }, 201);
      return true;
    }
    if (req.method === 'DELETE' && url.pathname === '/api/v1/nodes/f1') {
      res.writeHead(204, { 'X-Request-Id': REQUEST_ID });
      res.end();
      return true;
    }
    if (req.method === 'GET' && url.pathname === '/api/v1/search') {
      sendData(res, [{ id: 'f1', kind: 'file', name: 'a.txt' }], 200, {
        next_page_token: null,
      });
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);

  const page = await drive.list({
    parentId: 'root-1',
    category: 'image',
    sort: 'name',
    order: 'asc',
    pageSize: 50,
    pageToken: 'tok-1',
  });
  assert.equal(page.items[0].id, 'f1');
  assert.equal(page.nextPageToken, 'tok-2');
  const listUrl = new URL(requests[0].url, 'http://mock');
  assert.equal(listUrl.searchParams.get('parent_id'), 'root-1');
  assert.equal(listUrl.searchParams.get('category'), 'image');
  assert.equal(listUrl.searchParams.get('sort'), 'name');
  assert.equal(listUrl.searchParams.get('order'), 'asc');
  assert.equal(listUrl.searchParams.get('page_size'), '50');
  assert.equal(listUrl.searchParams.get('page_token'), 'tok-1');

  assert.equal((await drive.getNode('f1')).name, 'a.txt');

  const folder = await drive.createFolder('Docs', 'root-1');
  assert.equal(folder.id, 'd1');
  assert.deepEqual(JSON.parse(requests[2].body.toString()), {
    kind: 'folder',
    name: 'Docs',
    parent_id: 'root-1',
  });

  await drive.deleteNode('f1');
  assert.equal(requests[3].method, 'DELETE');

  const hits = await drive.search('report', { pageSize: 5 });
  assert.equal(hits.items.length, 1);
  assert.equal(hits.nextPageToken, null);
  const searchUrl = new URL(requests[4].url, 'http://mock');
  assert.equal(searchUrl.searchParams.get('q'), 'report');
  assert.equal(searchUrl.searchParams.get('page_size'), '5');
  assertApiKey(requests);
});

test('server errors map to OpenDriveError with status, code, requestId', async (t) => {
  const { baseUrl } = await startMock(t, (req, res) => {
    if (req.url === '/api/v1/nodes/missing') {
      sendError(res, 404, 'not_found');
      return true;
    }
    if (req.url === '/api/v1/nodes') {
      sendError(res, 400, 'validation_failed', 'list.invalid_sort', {
        details: { detail: 'list.invalid_sort' },
      });
      return true;
    }
    if (req.url === '/api/v1/search?q=x') {
      // Rate-limit answers carry Retry-After; the envelope wraps the
      // bare {code, message} body the same way.
      sendJson(
        res,
        429,
        { error: { code: 'rate_limited', message: 'rate_limited', request_id: REQUEST_ID } },
        { 'Retry-After': '7' },
      );
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);

  await assert.rejects(drive.getNode('missing'), (error) => {
    assert.ok(error instanceof OpenDriveError);
    assert.equal(error.status, 404);
    assert.equal(error.code, 'not_found');
    assert.equal(error.requestId, REQUEST_ID);
    assert.ok(!error.message.includes(API_KEY));
    return true;
  });
  await assert.rejects(drive.list(), (error) => {
    assert.equal(error.status, 400);
    assert.equal(error.code, 'validation_failed');
    assert.deepEqual(error.details, { detail: 'list.invalid_sort' });
    return true;
  });
  await assert.rejects(drive.search('x'), (error) => {
    assert.equal(error.status, 429);
    assert.equal(error.code, 'rate_limited');
    assert.equal(error.retryAfterSecs, 7);
    return true;
  });
});

/** A stateful tus mock: creation, chunk appends at exact offsets,
 * HEAD resume, and a status endpoint that completes after
 * `pollsBeforeComplete` polls. */
function tusMock({ pollsBeforeComplete = 1, fileIdHeader = false } = {}) {
  const state = {
    stored: Buffer.alloc(0),
    declaredLength: null,
    polls: 0,
    patchOffsets: [],
    headCount: 0,
  };
  const handler = (req, res) => {
    const url = new URL(req.url, 'http://mock');
    if (req.method === 'POST' && url.pathname === '/api/v1/uploads') {
      state.declaredLength = Number(req.headers['upload-length']);
      state.createHeaders = req.headers;
      res.writeHead(201, {
        'Tus-Resumable': '1.0.0',
        Location: 'https://public.example.com/api/v1/uploads/up-1',
        'Upload-Offset': '0',
        'X-Request-Id': REQUEST_ID,
      });
      res.end();
      return true;
    }
    if (url.pathname === '/api/v1/uploads/up-1' && req.method === 'PATCH') {
      const offset = Number(req.headers['upload-offset']);
      state.patchOffsets.push(offset);
      assert.equal(req.headers['content-type'], 'application/offset+octet-stream');
      assert.equal(req.headers['tus-resumable'], '1.0.0');
      if (offset !== state.stored.length) {
        sendError(res, 409, 'offset_mismatch');
        return true;
      }
      state.stored = Buffer.concat([state.stored, req.body]);
      const headers = {
        'Tus-Resumable': '1.0.0',
        'Upload-Offset': String(state.stored.length),
        'X-Request-Id': REQUEST_ID,
      };
      if (fileIdHeader && state.stored.length === state.declaredLength) {
        headers['X-File-Id'] = 'file-9';
      }
      res.writeHead(204, headers);
      res.end();
      return true;
    }
    if (url.pathname === '/api/v1/uploads/up-1' && req.method === 'HEAD') {
      state.headCount += 1;
      res.writeHead(200, {
        'Tus-Resumable': '1.0.0',
        'Upload-Offset': String(state.stored.length),
        'Upload-Length': String(state.declaredLength),
        'X-Request-Id': REQUEST_ID,
      });
      res.end();
      return true;
    }
    if (url.pathname === '/api/v1/uploads/up-1' && req.method === 'GET') {
      state.polls += 1;
      const done = state.polls > pollsBeforeComplete;
      sendData(res, {
        id: 'up-1',
        status: done ? 'completed' : 'processing',
        file_id: done ? 'file-9' : null,
        upload_length: state.declaredLength,
        upload_offset: state.stored.length,
      });
      return true;
    }
    return false;
  };
  return { state, handler };
}

test('tus upload: create, chunked PATCH, poll until file_id', async (t) => {
  const { state, handler } = tusMock({ pollsBeforeComplete: 2 });
  const { baseUrl, requests } = await startMock(t, handler);
  const drive = client(baseUrl);
  const data = Buffer.from('0123456789'); // 10 bytes, chunks of 4
  const progress = [];
  const result = await drive.uploadFile(data, {
    name: 'rapport été.txt',
    parentId: 'folder-1',
    chunkSizeBytes: 4,
    pollIntervalMs: 1,
    onProgress: (p) => progress.push(p.loaded),
  });
  assert.deepEqual(result, {
    fileId: 'file-9',
    uploadId: 'up-1',
    name: 'rapport été.txt',
    size: 10,
  });
  assert.equal(state.stored.toString(), '0123456789');
  assert.deepEqual(state.patchOffsets, [0, 4, 8]);
  assert.deepEqual(progress, [4, 8, 10]);
  assert.equal(state.polls, 3);
  // Creation carried length + base64 metadata (UTF-8 name intact),
  // and the session URL was rebuilt on baseUrl even though the
  // server's Location named another host.
  assert.equal(state.createHeaders['upload-length'], '10');
  assert.equal(state.createHeaders['tus-resumable'], '1.0.0');
  const metadata = Object.fromEntries(
    state.createHeaders['upload-metadata'].split(',').map((pair) => {
      const [key, value] = pair.trim().split(' ');
      return [key, Buffer.from(value, 'base64').toString('utf8')];
    }),
  );
  assert.deepEqual(metadata, {
    filename: 'rapport été.txt',
    parent_id: 'folder-1',
  });
  assertApiKey(requests);
});

test('tus upload: 409 triggers HEAD resync and resumes from server offset', async (t) => {
  const { state, handler } = tusMock({ pollsBeforeComplete: 0 });
  let firstPatch = true;
  const { baseUrl } = await startMock(t, (req, res) => {
    // Simulate lost bytes: the first PATCH is acknowledged at
    // offset 4 but only 2 bytes actually landed, so the next PATCH
    // (at 4) mismatches and the client must HEAD and resend from 2.
    if (req.method === 'PATCH' && firstPatch) {
      firstPatch = false;
      state.stored = req.body.subarray(0, 2);
      state.patchOffsets.push(0);
      res.writeHead(204, {
        'Tus-Resumable': '1.0.0',
        'Upload-Offset': '4',
        'X-Request-Id': REQUEST_ID,
      });
      res.end();
      return true;
    }
    return handler(req, res);
  });
  const drive = client(baseUrl);
  const result = await drive.uploadFile(Buffer.from('0123456789'), {
    name: 'a.bin',
    chunkSizeBytes: 4,
    pollIntervalMs: 1,
  });
  assert.equal(result.fileId, 'file-9');
  assert.equal(state.stored.toString(), '0123456789');
  assert.equal(state.headCount, 1);
  assert.deepEqual(state.patchOffsets, [0, 4, 2, 6]);
});

test('tus upload: X-File-Id on the final PATCH skips polling', async (t) => {
  const { state, handler } = tusMock({ fileIdHeader: true });
  const { baseUrl } = await startMock(t, handler);
  const drive = client(baseUrl);
  const result = await drive.uploadFile(Buffer.from('abc'), { name: 'a.txt' });
  assert.equal(result.fileId, 'file-9');
  assert.equal(state.polls, 0);
});

test('tus upload: failed status and poll timeout surface as errors', async (t) => {
  const failing = await startMock(t, (req, res) => {
    const url = new URL(req.url, 'http://mock');
    if (req.method === 'POST' && url.pathname === '/api/v1/uploads') {
      res.writeHead(201, { Location: '/api/v1/uploads/up-2' });
      res.end();
      return true;
    }
    if (req.method === 'PATCH') {
      res.writeHead(204, { 'Upload-Offset': '3' });
      res.end();
      return true;
    }
    if (req.method === 'GET') {
      sendData(res, { id: 'up-2', status: 'failed', file_id: null });
      return true;
    }
    return false;
  });
  await assert.rejects(
    client(failing.baseUrl).uploadFile(Buffer.from('abc'), {
      name: 'a.txt',
      pollIntervalMs: 1,
    }),
    (error) => error instanceof OpenDriveError && error.code === 'upload_failed',
  );

  const stuck = await startMock(t, (req, res) => {
    const url = new URL(req.url, 'http://mock');
    if (req.method === 'POST' && url.pathname === '/api/v1/uploads') {
      res.writeHead(201, { Location: '/api/v1/uploads/up-3' });
      res.end();
      return true;
    }
    if (req.method === 'PATCH') {
      res.writeHead(204, { 'Upload-Offset': '3' });
      res.end();
      return true;
    }
    if (req.method === 'GET') {
      sendData(res, { id: 'up-3', status: 'processing', file_id: null });
      return true;
    }
    return false;
  });
  await assert.rejects(
    client(stuck.baseUrl).uploadFile(Buffer.from('abc'), {
      name: 'a.txt',
      pollIntervalMs: 1,
      pollTimeoutMs: 5,
    }),
    (error) => error instanceof OpenDriveError && error.code === 'upload_timeout',
  );
});

test('uploadSmall sends multipart file + parent_id; zero-byte uploadFile falls back to it', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    if (req.method === 'POST' && req.url === '/api/v1/files') {
      sendData(res, { id: 'file-1', kind: 'file', name: 'hello.txt' }, 201);
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);
  const file = await drive.uploadSmall(Buffer.from('hello world'), {
    name: 'hello.txt',
    parentId: 'folder-1',
  });
  assert.equal(file.id, 'file-1');
  const [request] = requests;
  assert.match(request.headers['content-type'], /^multipart\/form-data; boundary=/);
  const body = request.body.toString('latin1');
  assert.ok(body.includes('name="file"; filename="hello.txt"'), body);
  assert.ok(body.includes('hello world'), body);
  assert.ok(body.includes('name="parent_id"'), body);
  assert.ok(body.includes('folder-1'), body);
  assertApiKey(requests);

  // Zero-byte: no tus session is created; the multipart endpoint is
  // used and uploadId is null.
  const empty = await drive.uploadFile(new Uint8Array(0), { name: 'empty.txt' });
  assert.deepEqual(empty, {
    fileId: 'file-1',
    uploadId: null,
    name: 'empty.txt',
    size: 0,
  });
  assert.equal(requests.length, 2);
  assert.equal(requests[1].url, '/api/v1/files');
});

test('uploadFile accepts a path and a stream source', async (t) => {
  const { state, handler } = tusMock({ pollsBeforeComplete: 0 });
  const { baseUrl } = await startMock(t, handler);
  const drive = client(baseUrl);
  const dir = await mkdtemp(join(tmpdir(), 'open-drive-sdk-'));
  const path = join(dir, 'from-disk.txt');
  await writeFile(path, 'disk-bytes');
  const byPath = await drive.uploadFile(path, { pollIntervalMs: 1 });
  assert.equal(byPath.name, 'from-disk.txt');
  assert.equal(state.stored.toString(), 'disk-bytes');

  state.stored = Buffer.alloc(0);
  const byStream = await drive.uploadFile(
    Readable.from([Buffer.from('stream-'), Buffer.from('bytes')]),
    { name: 's.txt', pollIntervalMs: 1 },
  );
  assert.equal(byStream.size, 12);
  assert.equal(state.stored.toString(), 'stream-bytes');
});

test('createShareLink sends the exact body and validates the target', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    if (req.method === 'POST' && req.url === '/api/v1/shares') {
      sendData(res, {
        id: 'sh1',
        token: 'tok',
        url: 'https://drive.example.com/s/tok',
        role: 'viewer',
        has_password: true,
        hide_download: true,
        created_at: 1,
      });
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);
  const expires = new Date('2030-01-01T00:00:00Z');
  const share = await drive.createShareLink({
    fileId: 'file-1',
    password: 'pw',
    expiresAt: expires,
    downloadLimit: 3,
    label: 'for the team',
    hideDownload: true,
  });
  assert.equal(share.url, 'https://drive.example.com/s/tok');
  assert.deepEqual(JSON.parse(requests[0].body.toString()), {
    role: 'viewer',
    file_id: 'file-1',
    password: 'pw',
    expires_at: expires.getTime(),
    download_limit: 3,
    label: 'for the team',
    hide_download: true,
  });
  await assert.rejects(drive.createShareLink({}), /exactly one/);
  await assert.rejects(
    drive.createShareLink({ fileId: 'a', folderId: 'b' }),
    /exactly one/,
  );
  assert.equal(requests.length, 1, 'validation happens before any request');
});

test('createUploadToken mints a browser token', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    if (req.method === 'POST' && req.url === '/api/v1/tokens/upload') {
      sendData(res, {
        token: 'jwt',
        token_type: 'Bearer',
        expires_at: 123,
        expires_in_secs: 600,
        folder_id: 'folder-1',
        operations: ['upload'],
      });
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);
  const token = await drive.createUploadToken({
    folderId: 'folder-1',
    lifetimeSecs: 600,
  });
  assert.equal(token.token, 'jwt');
  assert.deepEqual(JSON.parse(requests[0].body.toString()), {
    folder_id: 'folder-1',
    lifetime_secs: 600,
  });
});

test('download returns bytes, downloadToFile writes them, errors map', async (t) => {
  const { baseUrl, requests } = await startMock(t, (req, res) => {
    if (req.url === '/api/v1/files/file-1/download') {
      res.writeHead(200, {
        'Content-Type': 'application/octet-stream',
        'Content-Disposition': 'attachment; filename="a.bin"',
        'X-Request-Id': REQUEST_ID,
      });
      res.end(Buffer.from([1, 2, 3, 4]));
      return true;
    }
    return false;
  });
  const drive = client(baseUrl);
  assert.deepEqual([...(await drive.download('file-1'))], [1, 2, 3, 4]);
  const dir = await mkdtemp(join(tmpdir(), 'open-drive-sdk-'));
  const path = join(dir, 'a.bin');
  assert.equal(await drive.downloadToFile('file-1', path), path);
  assert.deepEqual([...(await readFile(path))], [1, 2, 3, 4]);
  await assert.rejects(drive.download('nope'), (error) => {
    assert.equal(error.status, 404);
    assert.equal(error.code, 'not_found');
    return true;
  });
  assertApiKey(requests);
});

test('constructor validation and network failures never leak the key', async () => {
  assert.throws(() => new OpenDriveClient({ baseUrl: '', apiKey: API_KEY }), /baseUrl/);
  assert.throws(
    () => new OpenDriveClient({ baseUrl: 'https://x.example', apiKey: '' }),
    /apiKey/,
  );
  assert.throws(
    () => new OpenDriveClient({ baseUrl: 'not a url', apiKey: API_KEY }),
    /not a valid URL/,
  );
  const drive = new OpenDriveClient({
    baseUrl: 'https://drive.example.com',
    apiKey: API_KEY,
    fetch: async () => {
      throw new Error('socket hang up');
    },
  });
  await assert.rejects(drive.me(), (error) => {
    assert.ok(error instanceof OpenDriveError);
    assert.equal(error.status, 0);
    assert.equal(error.code, 'network_error');
    assert.ok(!error.message.includes(API_KEY));
    return true;
  });
});
