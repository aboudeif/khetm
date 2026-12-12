/**
 * Open Drive Node/TypeScript client (server-to-server).
 *
 * Zero runtime dependencies: built-in `fetch` (Node >= 18) plus
 * `node:fs` for path uploads/downloads. Auth is the `X-API-Key`
 * header; the key is held in a private field, sent only to the
 * configured `baseUrl`, and never logged or put in an error message.
 *
 * Uploads use tus 1.0.0 (resumable), mirroring the browser SDK in
 * `sdk/open-drive-sdk.js`: create → PATCH chunks (409 → HEAD resync)
 * → poll `GET /uploads/{id}` until the file id appears, unless the
 * final PATCH already carried it in a header.
 */

import { createWriteStream } from 'node:fs';
import { open, stat, unlink, writeFile } from 'node:fs/promises';
import { basename } from 'node:path';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

import {
  API_KEY_HEADER,
  API_PREFIX,
  DEFAULT_UPLOAD_NAME,
  FILE_ID_HEADERS,
  FOLDER_KIND,
  HTTP_STATUS,
  MAX_OFFSET_RESYNCS,
  MULTIPART_FILE_FIELD,
  MULTIPART_PARENT_FIELD,
  REQUEST_ID_HEADER,
  SDK_VERSION,
  TUS_CHUNK_CONTENT_TYPE,
  TUS_CHUNK_SIZE_BYTES,
  TUS_VERSION,
  UPLOAD_POLL_INTERVAL_MS,
  UPLOAD_POLL_TIMEOUT_MS,
} from './constants.js';
import { OpenDriveError, invalidArgument } from './errors.js';
import type {
  DriveNode,
  FileNode,
  FolderNode,
  Page,
  SearchHit,
  ShareLink,
  ShareRole,
  StorageUsage,
  UploadProgress,
  UploadResult,
  UploadToken,
  UserProfile,
} from './types.js';

/** Constructor options. `baseUrl` and `apiKey` have no defaults —
 * they are environment values and must come from the caller
 * (typically environment variables). */
export interface OpenDriveClientOptions {
  /** Server origin, e.g. `https://drive.example.com`. A trailing
   * slash or a trailing `/api/v1` is tolerated and stripped. */
  baseUrl: string;
  /** API key created in Settings, with the scopes your calls need
   * (see the README scope table). Never logged by this client. */
  apiKey: string;
  /** Injectable `fetch` (tests, proxies, instrumentation).
   * Defaults to the global `fetch`. */
  fetch?: typeof fetch;
}

/** Options for {@link OpenDriveClient.list}. */
export interface ListOptions {
  /** Folder to list; omit for the root listing. */
  parentId?: string;
  /** File category filter (`image` | `audio` | `video` | `other`).
   * With a category set, folders are never returned. */
  category?: string;
  /** Content-classification label filter. */
  classification?: string;
  sort?: 'created_at' | 'updated_at' | 'name' | 'size';
  order?: 'asc' | 'desc';
  pageSize?: number;
  /** Opaque cursor from a previous page's `nextPageToken`. */
  pageToken?: string;
}

/** Options for {@link OpenDriveClient.search}. */
export interface SearchOptions {
  /** Restrict the search to this folder's subtree. */
  parentId?: string;
  /** File category filter (`image` | `audio` | `video` | `other`). */
  kind?: string;
  sort?: 'relevance' | 'updated_at' | 'name' | 'created_at';
  order?: 'asc' | 'desc';
  pageSize?: number;
  pageToken?: string;
}

/**
 * What {@link OpenDriveClient.uploadFile} and `uploadSmall` accept:
 * a filesystem path (streamed from disk in chunks — preferred for
 * large files), raw bytes (`Uint8Array`/`Buffer`/`ArrayBuffer`), a
 * `Blob`/`File`, or an async iterable of byte chunks (e.g. a Node
 * `Readable` stream). Streams are buffered in memory first, because
 * tus resume needs random access and a known length; pass a path
 * for large files instead.
 */
export type UploadSource =
  | string
  | Uint8Array
  | ArrayBuffer
  | Blob
  | AsyncIterable<Uint8Array>;

/** Options for {@link OpenDriveClient.uploadFile}. */
export interface UploadOptions {
  /** File name to store. Defaults to the path/`File` name, else
   * `upload.bin`. */
  name?: string;
  /** Destination folder id; omit for the root folder. */
  parentId?: string;
  /** Called after each chunk the server acknowledges. */
  onProgress?: (progress: UploadProgress) => void;
  /** Bytes per tus PATCH chunk. Default 8 MiB. */
  chunkSizeBytes?: number;
  /** Milliseconds between completion polls. Default 1000. */
  pollIntervalMs?: number;
  /** Milliseconds before completion polling gives up.
   * Default 5 minutes. */
  pollTimeoutMs?: number;
}

/** Options for {@link OpenDriveClient.uploadSmall}. */
export interface UploadSmallOptions {
  name?: string;
  parentId?: string;
  /** MIME type for the multipart part. The server detects the real
   * type from the bytes regardless. */
  contentType?: string;
}

/** Options for {@link OpenDriveClient.createShareLink}. Exactly one
 * of `fileId` / `folderId` must be set. */
export interface CreateShareLinkOptions {
  fileId?: string;
  folderId?: string;
  /** Default `viewer` (least privilege). */
  role?: ShareRole;
  password?: string;
  /** Expiry as epoch milliseconds or a `Date`. Omit for the
   * server's default expiry. */
  expiresAt?: number | Date;
  downloadLimit?: number;
  label?: string;
  /** Hide the download button from viewers (deterrent only). */
  hideDownload?: boolean;
}

/** Options for {@link OpenDriveClient.createUploadToken}. */
export interface CreateUploadTokenOptions {
  /** Folder the browser uploads land in. Required by the server. */
  folderId: string;
  /** Operations the token may perform. The server currently
   * supports `['upload']` (the default). */
  operations?: string[];
  /** Token lifetime in seconds; the server clamps it to its
   * configured window (minutes, not hours). */
  lifetimeSecs?: number;
}

/** Internal random-access view over an {@link UploadSource}. */
interface ByteSource {
  size: number;
  defaultName: string | null;
  read(offset: number, length: number): Promise<Uint8Array>;
  close(): Promise<void>;
}

interface EnvelopeMeta {
  request_id?: string;
  next_page_token?: string | null;
  [key: string]: unknown;
}

const USER_AGENT = `open-drive-node-sdk/${SDK_VERSION}`;

export class OpenDriveClient {
  readonly #baseUrl: string;
  readonly #apiKey: string;
  readonly #fetch: typeof fetch;

  constructor(options: OpenDriveClientOptions) {
    if (!options || typeof options.baseUrl !== 'string' || options.baseUrl.trim() === '') {
      throw invalidArgument('OpenDriveClient requires a baseUrl');
    }
    if (typeof options.apiKey !== 'string' || options.apiKey === '') {
      throw invalidArgument('OpenDriveClient requires an apiKey');
    }
    let parsed: URL;
    try {
      parsed = new URL(options.baseUrl);
    } catch {
      throw invalidArgument(`baseUrl is not a valid URL: ${options.baseUrl}`);
    }
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      throw invalidArgument('baseUrl must start with http:// or https://');
    }
    // Tolerate a trailing slash and a baseUrl that already ends in
    // the API prefix; paths are appended from the origin (+ any
    // reverse-proxy path prefix the caller included).
    let base = options.baseUrl.replace(/\/+$/, '');
    if (base.endsWith(API_PREFIX)) {
      base = base.slice(0, -API_PREFIX.length).replace(/\/+$/, '');
    }
    this.#baseUrl = base;
    this.#apiKey = options.apiKey;
    const fetchImpl = options.fetch ?? globalThis.fetch;
    if (typeof fetchImpl !== 'function') {
      throw invalidArgument(
        'no fetch implementation available: use Node >= 18 or pass options.fetch',
      );
    }
    this.#fetch = fetchImpl;
  }

  /** Identity check: the user the API key belongs to.
   * Scope: any authenticated key. */
  async me(): Promise<UserProfile> {
    const { data } = await this.#json<{ user?: UserProfile } & UserProfile>(
      'GET',
      '/me',
    );
    return data.user ?? data;
  }

  /** Storage usage and effective quota cap.
   * Scope: `files:read` (see README). */
  async storageUsage(): Promise<StorageUsage> {
    const { data } = await this.#json<{ storage?: StorageUsage } & StorageUsage>(
      'GET',
      '/storage/usage',
    );
    return data.storage ?? data;
  }

  /** List one folder (root when `parentId` is omitted), cursor
   * paginated. Scope: `files:read`. */
  async list(options: ListOptions = {}): Promise<Page<DriveNode>> {
    const query = new URLSearchParams();
    setIfPresent(query, 'parent_id', options.parentId);
    setIfPresent(query, 'category', options.category);
    setIfPresent(query, 'classification', options.classification);
    setIfPresent(query, 'sort', options.sort);
    setIfPresent(query, 'order', options.order);
    setIfPresent(query, 'page_size', options.pageSize);
    setIfPresent(query, 'page_token', options.pageToken);
    const { data, meta } = await this.#json<DriveNode[]>('GET', '/nodes', { query });
    return { items: data, nextPageToken: meta.next_page_token ?? null };
  }

  /** Fetch one file or folder by id. Scope: `files:read`. */
  async getNode(id: string): Promise<DriveNode> {
    requireId(id, 'id');
    const { data } = await this.#json<DriveNode>(
      'GET',
      `/nodes/${encodeURIComponent(id)}`,
    );
    return data;
  }

  /** Create a folder (in the root when `parentId` is omitted).
   * Scope: `files:write`. */
  async createFolder(name: string, parentId?: string): Promise<FolderNode> {
    if (typeof name !== 'string' || name.trim() === '') {
      throw invalidArgument('createFolder requires a non-empty name');
    }
    const body: Record<string, unknown> = { kind: FOLDER_KIND, name };
    if (parentId !== undefined) {
      body.parent_id = parentId;
    }
    const { data } = await this.#json<FolderNode>('POST', '/folders', { body });
    return data;
  }

  /**
   * Upload a file with tus (resumable): create a session, PATCH
   * chunks, resync via HEAD on a 409 offset mismatch, then poll
   * until the server finishes processing and the file id exists.
   * Scope: `uploads:create` or `files:write`.
   *
   * Zero-byte sources are the one exception: the server's tus
   * implementation never finalizes a zero-length session, so an
   * empty file goes through the multipart endpoint instead (which
   * needs `files:write`) and the result's `uploadId` is `null`.
   */
  async uploadFile(
    source: UploadSource,
    options: UploadOptions = {},
  ): Promise<UploadResult> {
    const chunkSize = options.chunkSizeBytes ?? TUS_CHUNK_SIZE_BYTES;
    const pollIntervalMs = options.pollIntervalMs ?? UPLOAD_POLL_INTERVAL_MS;
    const pollTimeoutMs = options.pollTimeoutMs ?? UPLOAD_POLL_TIMEOUT_MS;
    if (!Number.isInteger(chunkSize) || chunkSize <= 0) {
      throw invalidArgument('chunkSizeBytes must be a positive integer');
    }
    if (pollIntervalMs < 0 || pollTimeoutMs <= 0) {
      throw invalidArgument('poll timings must be positive');
    }
    const bytes = await prepareSource(source);
    try {
      const name = options.name ?? bytes.defaultName ?? DEFAULT_UPLOAD_NAME;
      if (bytes.size === 0) {
        const file = await this.#uploadMultipart(bytes, name, options.parentId);
        options.onProgress?.({ loaded: 0, total: 0 });
        return { fileId: file.id, uploadId: null, name, size: 0 };
      }
      const { uploadId, uploadUrl, fileId: createdFileId } =
        await this.#createUploadSession(name, bytes.size, options.parentId);
      let knownFileId = createdFileId;
      let offset = 0;
      let resyncs = 0;
      while (offset < bytes.size) {
        const end = Math.min(offset + chunkSize, bytes.size);
        const chunk = await bytes.read(offset, end - offset);
        const response = await this.#request(uploadUrl, {
          method: 'PATCH',
          headers: {
            'Tus-Resumable': TUS_VERSION,
            'Content-Type': TUS_CHUNK_CONTENT_TYPE,
            'Upload-Offset': String(offset),
          },
          body: chunk,
        });
        if (response.status === HTTP_STATUS.CONFLICT) {
          await drain(response);
          resyncs += 1;
          if (resyncs > MAX_OFFSET_RESYNCS) {
            throw new OpenDriveError({
              status: response.status,
              code: 'upload_failed',
              message: `upload offset kept mismatching after ${MAX_OFFSET_RESYNCS} resyncs`,
              requestId: response.headers.get(REQUEST_ID_HEADER),
            });
          }
          offset = await this.#serverOffset(uploadUrl);
          if (offset > bytes.size) {
            throw new OpenDriveError({
              status: response.status,
              code: 'upload_failed',
              message: 'server upload offset is past the file size',
            });
          }
          options.onProgress?.({ loaded: offset, total: bytes.size });
          continue;
        }
        await this.#throwIfError(response);
        await drain(response);
        knownFileId = fileIdFromHeaders(response.headers) ?? knownFileId;
        const next = Number(response.headers.get('upload-offset'));
        if (!Number.isFinite(next) || next <= offset || next > bytes.size) {
          throw new OpenDriveError({
            status: response.status,
            code: 'upload_failed',
            message: 'upload stalled: server offset did not advance',
            requestId: response.headers.get(REQUEST_ID_HEADER),
          });
        }
        offset = next;
        options.onProgress?.({ loaded: offset, total: bytes.size });
      }
      const fileId = knownFileId ?? (await this.#pollUpload(uploadId, pollIntervalMs, pollTimeoutMs));
      return { fileId, uploadId, name, size: bytes.size };
    } finally {
      await bytes.close();
    }
  }

  /**
   * Upload a small file in one multipart `POST /files` request.
   * Simpler than tus, but not resumable and capped by the server's
   * small-upload limit. Returns the created file node.
   * Scope: `files:write`.
   */
  async uploadSmall(
    source: UploadSource,
    options: UploadSmallOptions = {},
  ): Promise<FileNode> {
    const bytes = await prepareSource(source);
    try {
      const name = options.name ?? bytes.defaultName ?? DEFAULT_UPLOAD_NAME;
      return await this.#uploadMultipart(
        bytes,
        name,
        options.parentId,
        options.contentType,
      );
    } finally {
      await bytes.close();
    }
  }

  /** Download a file's bytes into memory. For a folder id the
   * server returns a ZIP archive of its contents. For large files
   * prefer {@link downloadToFile}. Scope: `files:read`. */
  async download(id: string): Promise<Uint8Array> {
    const response = await this.#downloadResponse(id);
    return new Uint8Array(await response.arrayBuffer());
  }

  /** Download a file (or a folder, as ZIP) straight to disk,
   * streaming rather than buffering. Returns the destination path.
   * A failed download removes the partial file. Scope: `files:read`. */
  async downloadToFile(id: string, path: string): Promise<string> {
    if (typeof path !== 'string' || path === '') {
      throw invalidArgument('downloadToFile requires a destination path');
    }
    const response = await this.#downloadResponse(id);
    try {
      if (response.body) {
        await pipeline(
          Readable.fromWeb(
            response.body as Parameters<typeof Readable.fromWeb>[0],
          ),
          createWriteStream(path),
        );
      } else {
        await writeFile(path, new Uint8Array(await response.arrayBuffer()));
      }
    } catch (error) {
      await unlink(path).catch(() => undefined);
      throw error;
    }
    return path;
  }

  /**
   * Create a public share link for a file or folder. The returned
   * `url`/`token` are shown exactly once — store them.
   * Scope: `shares:create`.
   */
  async createShareLink(options: CreateShareLinkOptions): Promise<ShareLink> {
    const hasFile = typeof options.fileId === 'string' && options.fileId !== '';
    const hasFolder =
      typeof options.folderId === 'string' && options.folderId !== '';
    if (hasFile === hasFolder) {
      throw invalidArgument(
        'createShareLink requires exactly one of fileId / folderId',
      );
    }
    const body: Record<string, unknown> = { role: options.role ?? 'viewer' };
    if (hasFile) body.file_id = options.fileId;
    if (hasFolder) body.folder_id = options.folderId;
    if (options.password !== undefined) body.password = options.password;
    if (options.expiresAt !== undefined) {
      body.expires_at =
        options.expiresAt instanceof Date
          ? options.expiresAt.getTime()
          : options.expiresAt;
    }
    if (options.downloadLimit !== undefined) {
      body.download_limit = options.downloadLimit;
    }
    if (options.label !== undefined) body.label = options.label;
    if (options.hideDownload !== undefined) {
      body.hide_download = options.hideDownload;
    }
    const { data } = await this.#json<ShareLink>('POST', '/shares', { body });
    return data;
  }

  /** Move a file or folder to the trash (recoverable server-side
   * until the retention window passes). Scope: `files:write`. */
  async deleteNode(id: string): Promise<void> {
    requireId(id, 'id');
    const response = await this.#request(
      this.#apiUrl(`/nodes/${encodeURIComponent(id)}`),
      { method: 'DELETE' },
    );
    await this.#throwIfError(response);
    await drain(response);
  }

  /** Search file/folder names and extracted content.
   * Scope: `files:read`. */
  async search(
    query: string,
    options: SearchOptions = {},
  ): Promise<Page<SearchHit>> {
    if (typeof query !== 'string' || query.trim() === '') {
      throw invalidArgument('search requires a non-empty query');
    }
    const params = new URLSearchParams({ q: query });
    setIfPresent(params, 'parent_id', options.parentId);
    setIfPresent(params, 'kind', options.kind);
    setIfPresent(params, 'sort', options.sort);
    setIfPresent(params, 'order', options.order);
    setIfPresent(params, 'page_size', options.pageSize);
    setIfPresent(params, 'page_token', options.pageToken);
    const { data, meta } = await this.#json<SearchHit[]>('GET', '/search', {
      query: params,
    });
    return { items: data, nextPageToken: meta.next_page_token ?? null };
  }

  /**
   * Mint a short-lived upload token for browser embedding: your
   * server calls this with the API key, then hands only the token
   * to the browser SDK (`sdk/open-drive-sdk.js`), which uploads
   * straight into `folderId`. Scope: `uploads:create` or
   * `files:write`.
   */
  async createUploadToken(
    options: CreateUploadTokenOptions,
  ): Promise<UploadToken> {
    requireId(options.folderId, 'folderId');
    const body: Record<string, unknown> = { folder_id: options.folderId };
    if (options.operations !== undefined) body.operations = options.operations;
    if (options.lifetimeSecs !== undefined) {
      body.lifetime_secs = options.lifetimeSecs;
    }
    const { data } = await this.#json<UploadToken>('POST', '/tokens/upload', {
      body,
    });
    return data;
  }

  // ---- internals ---------------------------------------------------

  #apiUrl(path: string, query?: URLSearchParams): string {
    const suffix = query && [...query.keys()].length > 0 ? `?${query}` : '';
    return `${this.#baseUrl}${API_PREFIX}${path}${suffix}`;
  }

  /** One HTTP call with the API key attached. Network failures
   * become `OpenDriveError` code `network_error` (status 0); the
   * underlying message never contains the key. */
  async #request(url: string, init: RequestInit): Promise<Response> {
    const headers = new Headers(init.headers);
    headers.set(API_KEY_HEADER, this.#apiKey);
    headers.set('User-Agent', USER_AGENT);
    try {
      return await this.#fetch(url, { ...init, headers });
    } catch (error) {
      throw new OpenDriveError({
        status: 0,
        code: 'network_error',
        message: `request to Open Drive failed: ${
          error instanceof Error ? error.message : String(error)
        }`,
      });
    }
  }

  /** One JSON call: unwraps the `{data, meta}` envelope, maps the
   * `{error}` envelope (and bare `{code, message}` bodies) to
   * {@link OpenDriveError}. */
  async #json<T>(
    method: string,
    path: string,
    options: { query?: URLSearchParams; body?: unknown } = {},
  ): Promise<{ data: T; meta: EnvelopeMeta }> {
    const init: RequestInit = { method, headers: { Accept: 'application/json' } };
    if (options.body !== undefined) {
      init.headers = { ...init.headers, 'Content-Type': 'application/json' };
      init.body = JSON.stringify(options.body);
    }
    const response = await this.#request(this.#apiUrl(path, options.query), init);
    await this.#throwIfError(response);
    if (response.status === HTTP_STATUS.NO_CONTENT) {
      return { data: undefined as T, meta: {} };
    }
    const parsed: unknown = await response.json().catch(() => null);
    if (parsed !== null && typeof parsed === 'object' && 'data' in parsed) {
      const envelope = parsed as { data: T; meta?: EnvelopeMeta };
      return { data: envelope.data, meta: envelope.meta ?? {} };
    }
    // Tolerate a bare body (no envelope) rather than failing.
    return { data: parsed as T, meta: {} };
  }

  /** Throw the mapped {@link OpenDriveError} when `response` is an
   * error status; consume nothing on success. */
  async #throwIfError(response: Response): Promise<void> {
    if (response.ok) {
      return;
    }
    const text = await response.text().catch(() => '');
    let code = `http_${response.status}`;
    let message = `Open Drive request failed (${response.status})`;
    let details: unknown;
    let requestId = response.headers.get(REQUEST_ID_HEADER);
    try {
      const parsed: unknown = JSON.parse(text);
      if (parsed !== null && typeof parsed === 'object') {
        const record = parsed as Record<string, unknown>;
        const errorBody =
          record.error !== null && typeof record.error === 'object'
            ? (record.error as Record<string, unknown>)
            : record;
        if (typeof errorBody.code === 'string') code = errorBody.code;
        if (typeof errorBody.message === 'string') message = errorBody.message;
        if ('details' in errorBody) details = errorBody.details;
        if (typeof errorBody.request_id === 'string') {
          requestId = errorBody.request_id;
        }
      }
    } catch {
      // Non-JSON error body: keep the status-derived code/message.
    }
    const retryAfter = Number(response.headers.get('retry-after'));
    throw new OpenDriveError({
      status: response.status,
      code,
      message,
      requestId,
      details,
      retryAfterSecs:
        response.status === HTTP_STATUS.TOO_MANY_REQUESTS &&
        Number.isFinite(retryAfter)
          ? retryAfter
          : null,
    });
  }

  async #downloadResponse(id: string): Promise<Response> {
    requireId(id, 'id');
    const response = await this.#request(
      this.#apiUrl(`/files/${encodeURIComponent(id)}/download`),
      { method: 'GET' },
    );
    await this.#throwIfError(response);
    return response;
  }

  async #uploadMultipart(
    bytes: ByteSource,
    name: string,
    parentId: string | undefined,
    contentType?: string,
  ): Promise<FileNode> {
    const content = await bytes.read(0, bytes.size);
    const form = new FormData();
    form.append(
      MULTIPART_FILE_FIELD,
      new Blob([Buffer.from(content)], contentType ? { type: contentType } : {}),
      name,
    );
    if (parentId !== undefined) {
      form.append(MULTIPART_PARENT_FIELD, parentId);
    }
    // No Content-Type header here: fetch sets the multipart
    // boundary itself.
    const response = await this.#request(this.#apiUrl('/files'), {
      method: 'POST',
      headers: { Accept: 'application/json' },
      body: form,
    });
    await this.#throwIfError(response);
    const parsed: unknown = await response.json().catch(() => null);
    if (parsed !== null && typeof parsed === 'object' && 'data' in parsed) {
      return (parsed as { data: FileNode }).data;
    }
    return parsed as FileNode;
  }

  /** tus creation. The session URL is rebuilt on `baseUrl` from the
   * id in the server's `Location`, so the API key is only ever sent
   * to the configured origin even when the server's public URL
   * names a different host. */
  async #createUploadSession(
    name: string,
    size: number,
    parentId: string | undefined,
  ): Promise<{ uploadId: string; uploadUrl: string; fileId: string | null }> {
    const metadata = [`filename ${base64Utf8(name)}`];
    if (parentId !== undefined) {
      metadata.push(`parent_id ${base64Utf8(parentId)}`);
    }
    const response = await this.#request(this.#apiUrl('/uploads'), {
      method: 'POST',
      headers: {
        'Tus-Resumable': TUS_VERSION,
        'Upload-Length': String(size),
        'Upload-Metadata': metadata.join(','),
      },
    });
    await this.#throwIfError(response);
    await drain(response);
    const location = response.headers.get('location') ?? '';
    const uploadId = location
      .split(/[?#]/)[0]
      ?.split('/')
      .filter((part) => part !== '')
      .at(-1);
    if (!uploadId) {
      throw new OpenDriveError({
        status: response.status,
        code: 'upload_failed',
        message: 'upload creation returned no Location header',
        requestId: response.headers.get(REQUEST_ID_HEADER),
      });
    }
    return {
      uploadId,
      uploadUrl: this.#apiUrl(`/uploads/${encodeURIComponent(uploadId)}`),
      fileId: fileIdFromHeaders(response.headers),
    };
  }

  /** The server's offset for a session (tus HEAD resume). */
  async #serverOffset(uploadUrl: string): Promise<number> {
    const response = await this.#request(uploadUrl, {
      method: 'HEAD',
      headers: { 'Tus-Resumable': TUS_VERSION },
    });
    await this.#throwIfError(response);
    await drain(response);
    const offset = Number(response.headers.get('upload-offset'));
    if (!Number.isFinite(offset) || offset < 0) {
      throw new OpenDriveError({
        status: response.status,
        code: 'upload_failed',
        message: 'upload resume returned no valid Upload-Offset',
        requestId: response.headers.get(REQUEST_ID_HEADER),
      });
    }
    return offset;
  }

  /** Poll `GET /uploads/{id}` until processing completes. A failed
   * session reads back as 404 and an expired one as 410 on this
   * server; both surface as the mapped server error. */
  async #pollUpload(
    uploadId: string,
    pollIntervalMs: number,
    pollTimeoutMs: number,
  ): Promise<string> {
    const deadline = Date.now() + pollTimeoutMs;
    for (;;) {
      const { data } = await this.#json<{
        status?: string;
        file_id?: string | null;
      }>('GET', `/uploads/${encodeURIComponent(uploadId)}`);
      if (data.status === 'completed' && data.file_id) {
        return data.file_id;
      }
      if (data.status === 'failed' || data.status === 'expired') {
        throw new OpenDriveError({
          status: 0,
          code: 'upload_failed',
          message: `upload ${data.status}`,
        });
      }
      if (Date.now() + pollIntervalMs > deadline) {
        throw new OpenDriveError({
          status: 0,
          code: 'upload_timeout',
          message: `upload processing did not finish within ${pollTimeoutMs} ms (upload ${uploadId} may still complete server-side)`,
        });
      }
      await sleep(pollIntervalMs);
    }
  }
}

function requireId(value: string, field: string): void {
  if (typeof value !== 'string' || value === '') {
    throw invalidArgument(`${field} must be a non-empty string`);
  }
}

function setIfPresent(
  params: URLSearchParams,
  key: string,
  value: string | number | undefined,
): void {
  if (value !== undefined) {
    params.set(key, String(value));
  }
}

function base64Utf8(text: string): string {
  return Buffer.from(text, 'utf8').toString('base64');
}

function fileIdFromHeaders(headers: Headers): string | null {
  for (const header of FILE_ID_HEADERS) {
    const value = headers.get(header);
    if (value) {
      return value;
    }
  }
  return null;
}

/** Consume a response body we do not need, so the connection can be
 * reused. */
async function drain(response: Response): Promise<void> {
  await response.arrayBuffer().catch(() => undefined);
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Normalize any {@link UploadSource} to random-access bytes. */
async function prepareSource(source: UploadSource): Promise<ByteSource> {
  if (typeof source === 'string') {
    const info = await stat(source);
    if (!info.isFile()) {
      throw invalidArgument(`upload source is not a file: ${source}`);
    }
    const handle = await open(source, 'r');
    return {
      size: info.size,
      defaultName: basename(source),
      async read(offset, length) {
        const buffer = Buffer.alloc(length);
        const { bytesRead } = await handle.read(buffer, 0, length, offset);
        return buffer.subarray(0, bytesRead);
      },
      async close() {
        await handle.close();
      },
    };
  }
  if (source instanceof Uint8Array || source instanceof ArrayBuffer) {
    const bytes =
      source instanceof ArrayBuffer ? new Uint8Array(source) : source;
    return memorySource(bytes, null);
  }
  if (typeof Blob !== 'undefined' && source instanceof Blob) {
    const name =
      'name' in source && typeof source.name === 'string' && source.name !== ''
        ? source.name
        : null;
    return {
      size: source.size,
      defaultName: name,
      async read(offset, length) {
        return new Uint8Array(
          await source.slice(offset, offset + length).arrayBuffer(),
        );
      },
      async close() {},
    };
  }
  if (
    source !== null &&
    typeof source === 'object' &&
    Symbol.asyncIterator in source
  ) {
    // A stream has no length and no random access, both of which
    // tus resume needs — buffer it (documented on UploadSource).
    const chunks: Uint8Array[] = [];
    let size = 0;
    for await (const chunk of source as AsyncIterable<Uint8Array>) {
      const bytes =
        chunk instanceof Uint8Array ? chunk : new Uint8Array(chunk as ArrayBuffer);
      chunks.push(bytes);
      size += bytes.byteLength;
    }
    return memorySource(Buffer.concat(chunks, size), null);
  }
  throw invalidArgument(
    'upload source must be a file path, Uint8Array/Buffer, ArrayBuffer, Blob, or async iterable of bytes',
  );
}

function memorySource(bytes: Uint8Array, defaultName: string | null): ByteSource {
  return {
    size: bytes.byteLength,
    defaultName,
    async read(offset, length) {
      return bytes.subarray(offset, offset + length);
    },
    async close() {},
  };
}
