/**
 * khetm — typed Node.js/TypeScript client for a self-hosted
 * Khetm server. Zero runtime dependencies (Node >= 18).
 *
 * ```ts
 * import { KhetmClient } from 'khetm';
 *
 * const khetm = new KhetmClient({
 *   baseUrl: process.env.KHETM_URL,
 *   apiKey: process.env.KHETM_API_KEY,
 * });
 * const { fileId } = await khetm.uploadFile('./report.pdf');
 * const share = await khetm.createShareLink({ fileId });
 * console.log(share.url);
 * ```
 */

export { KhetmClient } from './client.js';
export type {
  CreateShareLinkOptions,
  CreateUploadTokenOptions,
  ListOptions,
  KhetmClientOptions,
  SearchOptions,
  UploadOptions,
  UploadSmallOptions,
  UploadSource,
} from './client.js';
export { KhetmError } from './errors.js';
export type { KhetmErrorOptions } from './errors.js';
export {
  SDK_VERSION,
  TUS_CHUNK_SIZE_BYTES,
  UPLOAD_POLL_INTERVAL_MS,
  UPLOAD_POLL_TIMEOUT_MS,
} from './constants.js';
export type {
  Capabilities,
  KhetmNode,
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
