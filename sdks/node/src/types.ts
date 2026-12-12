/**
 * Wire types mirroring the Open Drive server DTOs.
 *
 * Field names are exactly the server's JSON names (snake_case), so
 * what you read here is what the API sent — the SDK does not rename
 * DTO fields. (Method *options* are camelCase; see `client.ts`.)
 * Timestamps are epoch milliseconds, UTC, unless noted. Optional
 * fields may be absent rather than `null`: list items strip
 * null-valued keys server-side.
 */

/** Actions the caller may take on a node. */
export interface Capabilities {
  can_download: boolean;
  can_rename: boolean;
  can_move: boolean;
  can_delete: boolean;
  can_share: boolean;
  can_favorite: boolean;
  can_restore: boolean;
  can_comment: boolean;
}

/** One file, as returned by list / get / multipart upload. */
export interface FileNode {
  id: string;
  folder_id: string;
  owner_id: string;
  name: string;
  kind: 'file';
  detected_mime?: string | null;
  extension_mime?: string | null;
  /** Canonical MIME type (detected, else from the extension). */
  mime_type?: string | null;
  /** `image` | `audio` | `video` | `other` (server-defined). */
  category: string;
  mime_mismatch: boolean;
  width?: number | null;
  height?: number | null;
  duration_secs?: number | null;
  artist?: string | null;
  album?: string | null;
  genre?: string | null;
  title?: string | null;
  track_no?: number | null;
  date_taken?: number | null;
  has_gps: boolean;
  gps_latitude?: number | null;
  gps_longitude?: number | null;
  orientation?: number | null;
  camera?: string | null;
  codec?: string | null;
  has_artwork?: boolean;
  current_version_id?: string | null;
  /** Content version number. */
  current_version?: number | null;
  /** Metadata version — the optimistic-concurrency counter. */
  version: number;
  size_bytes?: number | null;
  checksum?: string | null;
  checksum_algorithm?: string | null;
  thumbnail_url?: string | null;
  /** `pending` | `ready` | `failed` | `none`. */
  thumbnail_status: string;
  classification?: string | null;
  is_favorite: boolean;
  unread_comment_count: number;
  capabilities: Capabilities;
  is_deleted: boolean;
  deleted_at?: number | null;
  created_at: number;
  updated_at: number;
}

/** One folder, as returned by list / get / create-folder. */
export interface FolderNode {
  id: string;
  parent_id?: string | null;
  owner_id: string;
  name: string;
  kind: 'folder';
  /** Metadata version — the optimistic-concurrency counter. */
  version: number;
  /** Live direct children (0 on a plain single-row fetch). */
  child_count: number;
  /** Aggregate live bytes in the subtree (0 on a plain fetch). */
  size_bytes: number;
  capabilities: Capabilities;
  is_favorite: boolean;
  is_deleted: boolean;
  deleted_at?: number | null;
  created_at: number;
  updated_at: number;
}

/** One entry of a listing: a file or a folder, discriminated by
 * `kind`. */
export type DriveNode = FileNode | FolderNode;

/** One cursor-paginated page. Pass `nextPageToken` back as
 * `pageToken` for the next page; `null` means the listing ended. */
export interface Page<T> {
  items: T[];
  nextPageToken: string | null;
}

/** The authenticated user (`GET /me`). */
export interface UserProfile {
  id: string;
  email: string;
  display_name: string;
  role: string;
  quota_bytes?: number | null;
  locale: string;
  theme: string;
  compression_preset: string;
  avatar_url?: string | null;
  created_at: number;
  updated_at: number;
}

/** Storage usage (`GET /storage/usage`). `total_bytes` is the
 * effective quota cap; `used_bytes` counts current versions only. */
export interface StorageUsage {
  used_bytes: number;
  versions_bytes: number;
  by_category: {
    image: number;
    video: number;
    audio: number;
    other: number;
  };
  calculated_at: number;
  total_bytes: number;
  quota_user_editable: boolean;
}

/** Role a share link grants its visitors. */
export type ShareRole = 'viewer' | 'editor' | 'uploader';

/**
 * A freshly created share link. `token` and `url` are returned
 * exactly once, at creation — store the URL if you need it again.
 */
export interface ShareLink {
  id: string;
  token: string;
  url: string;
  role: ShareRole;
  label?: string | null;
  has_password: boolean;
  /** Epoch milliseconds; absent/null when the link does not expire
   * beyond the server default. */
  expires_at?: number | null;
  download_limit?: number | null;
  hide_download: boolean;
  created_at: number;
}

/** One search hit (`GET /search`): name and extracted-content
 * matches over files and folders. */
export interface SearchHit {
  id: string;
  folder_id: string;
  name: string;
  /** Name with matched terms wrapped in the server's snippet
   * markers. */
  name_highlight: string;
  /** Excerpt around the first content match (empty for name-only). */
  excerpt: string;
  category: string;
  mime?: string | null;
  updated_at_ms: number;
  created_at_ms: number;
  /** Whether extracted content is indexed for this file. */
  indexed: boolean;
  thumbnail_status: string;
  /** BM25 score; more negative is a better match. */
  score: number;
  kind: 'file' | 'folder';
}

/**
 * A short-lived upload token for browser embedding
 * (`POST /tokens/upload`). Hand `token` to the browser SDK
 * (`sdk/open-drive-sdk.js` in the repo) — never hand it your API key.
 */
export interface UploadToken {
  token: string;
  token_type: string;
  /** Epoch milliseconds. */
  expires_at: number;
  expires_in_secs: number;
  folder_id: string;
  operations: string[];
}

/** Result of a completed tus upload. */
export interface UploadResult {
  /** The durable file id (exists only after processing succeeds). */
  fileId: string;
  /** The tus upload-session id, or `null` when the upload went
   * through the multipart fallback (zero-byte files — see
   * `uploadFile`). */
  uploadId: string | null;
  name: string;
  size: number;
}

/** Progress detail passed to an upload's `onProgress` callback. */
export interface UploadProgress {
  /** Bytes the server has acknowledged so far. */
  loaded: number;
  /** Total bytes to upload. */
  total: number;
}
