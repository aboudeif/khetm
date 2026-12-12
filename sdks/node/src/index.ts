/**
 * @aaboudeif/open-drive — typed Node.js/TypeScript client for a self-hosted
 * Open Drive server. Zero runtime dependencies (Node >= 18).
 *
 * ```ts
 * import { OpenDriveClient } from '@aaboudeif/open-drive';
 *
 * const drive = new OpenDriveClient({
 *   baseUrl: process.env.OPEN_DRIVE_URL,
 *   apiKey: process.env.OPEN_DRIVE_API_KEY,
 * });
 * const { fileId } = await drive.uploadFile('./report.pdf');
 * const share = await drive.createShareLink({ fileId });
 * console.log(share.url);
 * ```
 */

export { OpenDriveClient } from './client.js';
export type {
  CreateShareLinkOptions,
  CreateUploadTokenOptions,
  ListOptions,
  OpenDriveClientOptions,
  SearchOptions,
  UploadOptions,
  UploadSmallOptions,
  UploadSource,
} from './client.js';
export { OpenDriveError } from './errors.js';
export type { OpenDriveErrorOptions } from './errors.js';
export {
  SDK_VERSION,
  TUS_CHUNK_SIZE_BYTES,
  UPLOAD_POLL_INTERVAL_MS,
  UPLOAD_POLL_TIMEOUT_MS,
} from './constants.js';
export type {
  Capabilities,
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
