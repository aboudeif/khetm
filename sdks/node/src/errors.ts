import { NO_HTTP_STATUS } from './constants.js';

/** Fields carried by every {@link OpenDriveError}. */
export interface OpenDriveErrorOptions {
  /** HTTP status from the server, or 0 when no HTTP error status
   * applies (client-side validation, network failure, an upload
   * the server reported as failed/expired). */
  status: number;
  /** Stable machine-readable code: the server's error code
   * (e.g. `not_found`, `validation_failed`, `rate_limited`,
   * `storage.quota_exceeded`), or a client code (`network_error`,
   * `invalid_argument`, `upload_failed`, `upload_timeout`). */
  code: string;
  /** Human-readable detail. Never contains the API key or a token. */
  message: string;
  /** The server's `X-Request-Id` for this call, when one was sent —
   * quote it when reporting a problem against a server log. */
  requestId?: string | null;
  /** Structured detail from the server's error envelope, when sent
   * (for `validation_failed` this is `{ detail: "<message key>" }`). */
  details?: unknown;
  /** Seconds to wait before retrying, from a 429 `Retry-After`
   * header, when the server sent one. */
  retryAfterSecs?: number | null;
}

/**
 * The single error type every SDK method rejects with.
 *
 * Server failures keep the server's stable `code` and HTTP `status`;
 * branch on `code`/`status`, not on `message` text.
 */
export class OpenDriveError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId: string | null;
  readonly details: unknown;
  readonly retryAfterSecs: number | null;

  constructor(options: OpenDriveErrorOptions) {
    super(options.message);
    this.name = 'OpenDriveError';
    this.status = options.status;
    this.code = options.code;
    this.requestId = options.requestId ?? null;
    this.details = options.details;
    this.retryAfterSecs = options.retryAfterSecs ?? null;
  }
}

/** A caller mistake caught before any request was sent. */
export function invalidArgument(message: string): OpenDriveError {
  return new OpenDriveError({
    status: NO_HTTP_STATUS,
    code: 'invalid_argument',
    message,
  });
}
