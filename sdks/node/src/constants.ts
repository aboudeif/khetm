/**
 * Named constants for the Open Drive Node SDK.
 *
 * Every tunable number and wire string the client uses lives here, so
 * no magic values are scattered through the code (Technical
 * Requirements §6). Nothing environment-dependent (server URL, API
 * key) is defined here — those come from the caller.
 */

/** SDK version. Matches the Open Drive server release it targets. */
export const SDK_VERSION = '0.2.0';

/** API path prefix every endpoint lives under. */
export const API_PREFIX = '/api/v1';

/** Header carrying the server-to-server API key. */
export const API_KEY_HEADER = 'X-API-Key';

/** Header carrying the per-request correlation id, when present. */
export const REQUEST_ID_HEADER = 'x-request-id';

/** tus protocol version sent on every tus request. */
export const TUS_VERSION = '1.0.0';

/** Bytes per tus PATCH chunk (8 MiB). Larger chunks mean fewer
 * round-trips; the trade-off is more bytes re-sent after a dropped
 * connection. Override per upload with `chunkSizeBytes`. */
export const TUS_CHUNK_SIZE_BYTES = 8 * 1024 * 1024;

/** Content-Type of a tus PATCH chunk body (tus core protocol). */
export const TUS_CHUNK_CONTENT_TYPE = 'application/offset+octet-stream';

/** Response header carrying the promoted file id on the final tus
 * PATCH (and on creation-with-upload), when the server already knows
 * it. The browser SDK checks `x-opendrive-file-id`; the server sends
 * `x-file-id`. Both are honoured. */
export const FILE_ID_HEADERS = ['x-file-id', 'x-opendrive-file-id'] as const;

/** Milliseconds between upload-status polls after the last chunk. */
export const UPLOAD_POLL_INTERVAL_MS = 1000;

/** Milliseconds before polling for upload completion gives up
 * (5 minutes). Processing a very large file can take longer;
 * override per upload with `pollTimeoutMs`. */
export const UPLOAD_POLL_TIMEOUT_MS = 5 * 60 * 1000;

/** How many times a single upload may resync its offset via HEAD
 * after a 409 before giving up. Bounds the resume loop so a server
 * that keeps rejecting offsets cannot spin the client forever. */
export const MAX_OFFSET_RESYNCS = 16;

/** Default file name when the caller supplies bytes/a stream with no
 * name of their own and passes no `name` option. */
export const DEFAULT_UPLOAD_NAME = 'upload.bin';

/** Multipart form field carrying the file in `POST /files`. */
export const MULTIPART_FILE_FIELD = 'file';

/** Multipart form field carrying the destination folder id. */
export const MULTIPART_PARENT_FIELD = 'parent_id';

/** Folder `kind` discriminator sent to `POST /folders`. */
export const FOLDER_KIND = 'folder';

/** HTTP status codes the client branches on by name. */
export const HTTP_STATUS = {
  OK: 200,
  CREATED: 201,
  NO_CONTENT: 204,
  CONFLICT: 409,
  GONE: 410,
  TOO_MANY_REQUESTS: 429,
} as const;

/** `status` value on an {@link OpenDriveError} that never reached the
 * server (client-side validation or a network failure). */
export const NO_HTTP_STATUS = 0;
