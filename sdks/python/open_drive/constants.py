"""Named constants for the Open Drive Python SDK.

Every tunable number and protocol string lives here (Technical
Requirements §6: no magic numbers, no hardcoded environment values).
The base URL and API key are never constants — they come from the
``OpenDriveClient`` constructor.
"""

#: SDK version. Versioned independently of the Open Drive server;
#: keep in sync with ``version`` in ``sdks/python/pyproject.toml``.
SDK_VERSION = "0.1.0"

#: Path prefix of the versioned HTTP API on every Open Drive server.
API_PREFIX = "/api/v1"

#: Header carrying the server-to-server API key.
API_KEY_HEADER = "X-API-Key"

#: User-Agent sent with every request (identifies the SDK, no secrets).
USER_AGENT = f"open-drive-python/{SDK_VERSION}"

#: Default per-request timeout in seconds (connect + read of one
#: request; a tus upload is many requests, each bounded by this).
DEFAULT_TIMEOUT_SECONDS = 30.0

#: tus protocol version sent as ``Tus-Resumable`` on every tus request.
TUS_VERSION = "1.0.0"

#: Content type of a tus PATCH chunk (tus core protocol).
TUS_CHUNK_CONTENT_TYPE = "application/offset+octet-stream"

#: Bytes per tus PATCH chunk (1 MiB, same as the browser SDK).
TUS_CHUNK_SIZE_BYTES = 1024 * 1024

#: Upload-Metadata keys the server reads at tus creation time.
TUS_METADATA_FILENAME_KEY = "filename"
TUS_METADATA_PARENT_ID_KEY = "parent_id"

#: Response headers that may carry the finished file id on the final
#: tus PATCH (the server sends ``X-File-Id``; the browser SDK also
#: accepts the ``X-OpenDrive-File-Id`` spelling, so we check both).
FILE_ID_HEADERS = ("x-file-id", "x-opendrive-file-id")

#: Seconds between upload-status polls while the server processes a
#: finished tus upload.
POLL_INTERVAL_SECONDS = 1.0

#: Seconds before polling for upload completion gives up (5 minutes).
POLL_TIMEOUT_SECONDS = 5 * 60.0

#: How many consecutive 409 offset resyncs (HEAD + resume) one upload
#: tolerates without the offset advancing before giving up. Guards
#: against an infinite resume loop against a misbehaving server.
MAX_OFFSET_RESYNC_ATTEMPTS = 10

#: Upload-session statuses reported by ``GET /uploads/{id}``.
UPLOAD_STATUS_COMPLETED = "completed"
UPLOAD_STATUS_FAILED = "failed"
UPLOAD_STATUS_EXPIRED = "expired"

#: Bytes read per iteration when streaming a download to a file.
DOWNLOAD_CHUNK_SIZE_BYTES = 64 * 1024

#: Default role for a new share link (viewer | editor | uploader).
DEFAULT_SHARE_ROLE = "viewer"

#: Folder-creation discriminator the server requires in the JSON body
#: of ``POST /folders``.
FOLDER_KIND = "folder"

#: Multipart field names for the small-file upload (``POST /files``).
MULTIPART_FILE_FIELD = "file"
MULTIPART_PARENT_ID_FIELD = "parent_id"

#: Prefix of the generated multipart boundary (followed by random hex).
MULTIPART_BOUNDARY_PREFIX = "open-drive-"

#: Fallback content type for a multipart file part whose type cannot
#: be guessed from its name.
FALLBACK_CONTENT_TYPE = "application/octet-stream"

#: HTTP statuses the client treats specially.
HTTP_STATUS_NO_CONTENT = 204
HTTP_STATUS_CONFLICT = 409
HTTP_STATUS_CREATED = 201

#: ``OpenDriveError.status`` for failures with no HTTP response at all
#: (network error, poll timeout, stalled upload).
NO_HTTP_STATUS = 0
