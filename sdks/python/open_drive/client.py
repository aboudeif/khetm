"""Synchronous Open Drive client (standard library only).

Server-to-server use: construct with the server's base URL and an
API key, then call methods. The key is sent as ``X-API-Key`` on
every request and is never logged or included in error messages.

    client = OpenDriveClient("https://drive.example.com", api_key)
    result = client.upload_file("report.pdf")
    link = client.create_share_link(file_id=result.file_id)
    print(link.url)

Uploads use tus 1.0.0 (resumable, chunked) by default — the same
protocol handling as the browser SDK in ``sdk/open-drive-sdk.js``:
creation with base64 ``Upload-Metadata``, PATCH chunks, a HEAD
resync on a 409 offset mismatch, then polling the status endpoint
until the server finishes processing and the durable file id exists.
"""

from __future__ import annotations

import base64
import json
import mimetypes
import os
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple, Union

from . import constants as _c
from .errors import OpenDriveError
from .models import (
    Node,
    NodePage,
    SearchHit,
    SearchPage,
    ShareLink,
    StorageUsage,
    UploadResult,
    UploadStatus,
    UploadToken,
    User,
)

#: Progress callback for uploads: ``progress(loaded_bytes, total_bytes)``.
ProgressCallback = Callable[[int, int], None]

PathLike = Union[str, os.PathLike]


class OpenDriveClient:
    """Client for one Open Drive server, authenticated by API key.

    Args:
        base_url: Server origin, e.g. ``"https://drive.example.com"``
            (a trailing ``/api/v1`` is tolerated and stripped).
        api_key: API key with the scopes the calls you make need
            (see the README's scopes table).
        opener: Optional transport for tests — a callable taking
            ``(urllib.request.Request, timeout=...)`` and returning a
            response context manager, like
            ``urllib.request.OpenerDirector.open``. Defaults to a
            plain urllib opener.
        timeout: Per-request timeout in seconds.
    """

    def __init__(
        self,
        base_url: str,
        api_key: str,
        opener: Optional[Callable[..., Any]] = None,
        timeout: float = _c.DEFAULT_TIMEOUT_SECONDS,
    ) -> None:
        if not base_url or not str(base_url).strip():
            raise ValueError("base_url is required")
        if not api_key:
            raise ValueError("api_key is required")
        base = str(base_url).rstrip("/")
        if base.endswith(_c.API_PREFIX):
            base = base[: -len(_c.API_PREFIX)].rstrip("/")
        self._base_url = base
        self._api_key = api_key
        self._timeout = timeout
        self._open = opener if opener is not None else urllib.request.build_opener().open

    def __repr__(self) -> str:
        # Never include the API key.
        return f"OpenDriveClient(base_url={self._base_url!r})"

    @property
    def base_url(self) -> str:
        return self._base_url

    # ------------------------------------------------------------------
    # Identity / storage
    # ------------------------------------------------------------------

    def me(self) -> User:
        """The API key owner's profile. Any authenticated key may call
        this (no specific scope)."""
        data = self._json("GET", "/me")
        return User.from_dict(_unwrap_key(data, "user"))

    def storage_usage(self) -> StorageUsage:
        """Used bytes vs. the effective quota cap. Scope: files:read."""
        data = self._json("GET", "/storage/usage")
        return StorageUsage.from_dict(_unwrap_key(data, "storage"))

    # ------------------------------------------------------------------
    # Nodes (files + folders)
    # ------------------------------------------------------------------

    def list(
        self,
        parent_id: Optional[str] = None,
        category: Optional[str] = None,
        sort: Optional[str] = None,
        order: Optional[str] = None,
        page_size: Optional[int] = None,
        page_token: Optional[str] = None,
    ) -> NodePage:
        """List one folder's children (root when ``parent_id`` is
        omitted). ``sort``: created_at | updated_at | name | size;
        ``order``: asc | desc. Scope: files:read."""
        params = _query_params(
            parent_id=parent_id,
            category=category,
            sort=sort,
            order=order,
            page_size=page_size,
            page_token=page_token,
        )
        data, meta = self._json_page("GET", "/nodes", params)
        return NodePage(
            items=[Node.from_dict(item) for item in data],
            next_page_token=meta.get("next_page_token"),
        )

    #: Alias for :meth:`list` (the name shadows the builtin).
    list_nodes = list

    def get_node(self, node_id: str) -> Node:
        """One file or folder by id. Scope: files:read."""
        data = self._json("GET", f"/nodes/{_quote(node_id)}")
        return Node.from_dict(data)

    def create_folder(self, name: str, parent_id: Optional[str] = None) -> Node:
        """Create a folder (in the root when ``parent_id`` is
        omitted). Scope: files:write."""
        body: Dict[str, Any] = {"kind": _c.FOLDER_KIND, "name": name}
        if parent_id is not None:
            body["parent_id"] = parent_id
        data = self._json("POST", "/folders", body=body)
        return Node.from_dict(data)

    def delete_node(self, node_id: str) -> None:
        """Move a file or folder to the trash. Scope: files:write."""
        self._json("DELETE", f"/nodes/{_quote(node_id)}")

    def search(
        self,
        query: str,
        page_size: Optional[int] = None,
        page_token: Optional[str] = None,
    ) -> SearchPage:
        """Full-text + filename search. Scope: files:read."""
        params = _query_params(q=query, page_size=page_size, page_token=page_token)
        data, meta = self._json_page("GET", "/search", params)
        return SearchPage(
            items=[SearchHit.from_dict(item) for item in data],
            next_page_token=meta.get("next_page_token"),
        )

    # ------------------------------------------------------------------
    # Uploads
    # ------------------------------------------------------------------

    def upload_file(
        self,
        path: PathLike,
        parent_id: Optional[str] = None,
        progress: Optional[ProgressCallback] = None,
        name: Optional[str] = None,
        chunk_size: int = _c.TUS_CHUNK_SIZE_BYTES,
        poll_interval: float = _c.POLL_INTERVAL_SECONDS,
        poll_timeout: float = _c.POLL_TIMEOUT_SECONDS,
    ) -> UploadResult:
        """Upload a file with tus (resumable, any size) and wait until
        the server finished processing it.

        ``progress(loaded, total)`` fires after each chunk.
        Scope: uploads:create or files:write. Zero-byte files are the
        one exception: the server's tus implementation cannot finalise
        an empty upload, so they go through the multipart route
        instead (scope: files:write) and the result's ``upload_id``
        is ``None``.
        """
        file_path = Path(path)
        total = file_path.stat().st_size
        file_name = name or file_path.name

        if total == 0:
            node = self.upload_small(
                file_path, parent_id=parent_id, name=file_name
            )
            if progress is not None:
                progress(0, 0)
            return UploadResult(
                file_id=node.id, upload_id=None, name=file_name, size=0
            )

        upload_id, offset, known_file_id = self._tus_create(
            file_name, total, parent_id
        )
        upload_path = f"/uploads/{_quote(upload_id)}"

        resyncs_without_progress = 0
        with file_path.open("rb") as handle:
            while offset < total:
                handle.seek(offset)
                chunk = handle.read(chunk_size)
                status, headers, body = self._raw(
                    "PATCH",
                    upload_path,
                    headers={
                        "Tus-Resumable": _c.TUS_VERSION,
                        "Content-Type": _c.TUS_CHUNK_CONTENT_TYPE,
                        "Upload-Offset": str(offset),
                    },
                    body=chunk,
                )
                if status == _c.HTTP_STATUS_CONFLICT:
                    # Offset mismatch: ask the server where it is and
                    # resume from there (tus core protocol).
                    server_offset = self._tus_server_offset(upload_path)
                    if server_offset == offset:
                        resyncs_without_progress += 1
                        if resyncs_without_progress > _c.MAX_OFFSET_RESYNC_ATTEMPTS:
                            raise OpenDriveError(
                                status,
                                "upload_offset_stuck",
                                "upload offset did not advance after "
                                f"{_c.MAX_OFFSET_RESYNC_ATTEMPTS} resync attempts",
                                request_id=headers.get("x-request-id"),
                            )
                    else:
                        resyncs_without_progress = 0
                    offset = server_offset
                    if progress is not None:
                        progress(offset, total)
                    continue
                if status >= 400:
                    raise _error_from(status, headers, body)
                known_file_id = _file_id_from_headers(headers) or known_file_id
                new_offset = _int_header(headers, "upload-offset")
                if new_offset is None or new_offset <= offset:
                    raise OpenDriveError(
                        status,
                        "upload_stalled",
                        "upload stalled: server offset did not advance",
                        request_id=headers.get("x-request-id"),
                    )
                offset = new_offset
                resyncs_without_progress = 0
                if progress is not None:
                    progress(offset, total)

        file_id = known_file_id or self._poll_upload(
            upload_id, poll_interval, poll_timeout
        )
        return UploadResult(
            file_id=file_id, upload_id=upload_id, name=file_name, size=total
        )

    def upload_small(
        self,
        path: PathLike,
        parent_id: Optional[str] = None,
        name: Optional[str] = None,
    ) -> Node:
        """Upload a small file in one multipart request
        (``POST /files``). The server caps this route's size
        (``small_upload_max_bytes``); use :meth:`upload_file` for
        anything large or resumable. Scope: files:write."""
        file_path = Path(path)
        file_name = name or file_path.name
        boundary = _c.MULTIPART_BOUNDARY_PREFIX + uuid.uuid4().hex
        body = _multipart_body(
            boundary, file_name, file_path.read_bytes(), parent_id
        )
        data = self._json(
            "POST",
            "/files",
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
            raw_body=body,
        )
        return Node.from_dict(data)

    def upload_status(self, upload_id: str) -> UploadStatus:
        """Status of one tus upload session."""
        data = self._json("GET", f"/uploads/{_quote(upload_id)}")
        return UploadStatus.from_dict(data)

    # ------------------------------------------------------------------
    # Download
    # ------------------------------------------------------------------

    def download(self, file_id: str) -> bytes:
        """Download a file's bytes into memory. Scope: files:read.
        For large files prefer :meth:`download_to_file`."""
        status, headers, body = self._raw(
            "GET", f"/files/{_quote(file_id)}/download"
        )
        if status >= 400:
            raise _error_from(status, headers, body)
        return body

    def download_to_file(self, file_id: str, path: PathLike) -> Path:
        """Stream a download to ``path``; returns the path written.
        Scope: files:read."""
        destination = Path(path)
        request = self._build_request(
            "GET", f"/files/{_quote(file_id)}/download", {}, None
        )
        try:
            response = self._open(request, timeout=self._timeout)
        except urllib.error.HTTPError as error:
            raise _error_from(
                error.code, _lower_headers(error.headers), error.read()
            ) from None
        except urllib.error.URLError as error:
            raise _network_error(error) from None
        with response, destination.open("wb") as handle:
            while True:
                chunk = response.read(_c.DOWNLOAD_CHUNK_SIZE_BYTES)
                if not chunk:
                    break
                handle.write(chunk)
        return destination

    # ------------------------------------------------------------------
    # Shares + browser upload tokens
    # ------------------------------------------------------------------

    def create_share_link(
        self,
        file_id: Optional[str] = None,
        folder_id: Optional[str] = None,
        role: str = _c.DEFAULT_SHARE_ROLE,
        password: Optional[str] = None,
        expires_at: Optional[int] = None,
        download_limit: Optional[int] = None,
        label: Optional[str] = None,
        hide_download: bool = False,
    ) -> ShareLink:
        """Create a share link for exactly one file or folder.

        ``role``: viewer | editor | uploader. ``expires_at`` is epoch
        milliseconds. The returned ``url``/``token`` are shown only
        once, here. Scope: shares:create.
        """
        if (file_id is None) == (folder_id is None):
            raise ValueError("pass exactly one of file_id / folder_id")
        body: Dict[str, Any] = {"role": role, "hide_download": hide_download}
        if file_id is not None:
            body["file_id"] = file_id
        if folder_id is not None:
            body["folder_id"] = folder_id
        if password is not None:
            body["password"] = password
        if expires_at is not None:
            body["expires_at"] = expires_at
        if download_limit is not None:
            body["download_limit"] = download_limit
        if label is not None:
            body["label"] = label
        data = self._json("POST", "/shares", body=body)
        return ShareLink.from_dict(data)

    def create_upload_token(
        self,
        folder_id: str,
        operations: Optional[List[str]] = None,
        lifetime_secs: Optional[int] = None,
    ) -> UploadToken:
        """Mint a short-lived upload JWT for browser embedding (hand
        the token — never the API key — to ``sdk/open-drive-sdk.js``).
        Scope: uploads:create or files:write."""
        body: Dict[str, Any] = {"folder_id": folder_id}
        if operations is not None:
            body["operations"] = operations
        if lifetime_secs is not None:
            body["lifetime_secs"] = lifetime_secs
        data = self._json("POST", "/tokens/upload", body=body)
        return UploadToken.from_dict(data)

    # ------------------------------------------------------------------
    # tus internals
    # ------------------------------------------------------------------

    def _tus_create(
        self, file_name: str, total: int, parent_id: Optional[str]
    ) -> Tuple[str, int, Optional[str]]:
        """Create a tus session; returns (upload_id, offset, file_id).

        The ``Location`` header is built by the server from its
        configured public URL, which may not be reachable from here,
        so only the upload id is taken from it and later requests go
        to this client's base URL (same handling as extracting the id
        in the browser SDK).
        """
        metadata = [
            f"{_c.TUS_METADATA_FILENAME_KEY} {_b64(file_name)}"
        ]
        if parent_id is not None:
            metadata.append(f"{_c.TUS_METADATA_PARENT_ID_KEY} {_b64(parent_id)}")
        status, headers, body = self._raw(
            "POST",
            "/uploads",
            headers={
                "Tus-Resumable": _c.TUS_VERSION,
                "Upload-Length": str(total),
                "Upload-Metadata": ",".join(metadata),
            },
            body=b"",
        )
        if status >= 400:
            raise _error_from(status, headers, body)
        location = headers.get("location", "")
        upload_id = _upload_id_from_location(location)
        if not upload_id:
            raise OpenDriveError(
                status,
                "upload_failed",
                "upload creation returned no Location header",
                request_id=headers.get("x-request-id"),
            )
        offset = _int_header(headers, "upload-offset") or 0
        return upload_id, offset, _file_id_from_headers(headers)

    def _tus_server_offset(self, upload_path: str) -> int:
        """The server's offset for an upload session (HEAD)."""
        status, headers, body = self._raw(
            "HEAD", upload_path, headers={"Tus-Resumable": _c.TUS_VERSION}
        )
        if status >= 400:
            raise _error_from(status, headers, body)
        return _int_header(headers, "upload-offset") or 0

    def _poll_upload(
        self, upload_id: str, poll_interval: float, poll_timeout: float
    ) -> str:
        """Poll the status endpoint until processing completes and
        the durable file id exists (or the upload fails/times out)."""
        deadline = time.monotonic() + poll_timeout
        while True:
            status = self.upload_status(upload_id)
            if status.status == _c.UPLOAD_STATUS_COMPLETED and status.file_id:
                return status.file_id
            if status.status in (
                _c.UPLOAD_STATUS_FAILED,
                _c.UPLOAD_STATUS_EXPIRED,
            ):
                raise OpenDriveError(
                    _c.NO_HTTP_STATUS,
                    f"upload_{status.status}",
                    f"upload {status.status} during server processing",
                )
            if time.monotonic() >= deadline:
                raise OpenDriveError(
                    _c.NO_HTTP_STATUS,
                    "upload_timeout",
                    "timed out waiting for the server to finish "
                    "processing the upload",
                )
            time.sleep(poll_interval)

    # ------------------------------------------------------------------
    # HTTP plumbing
    # ------------------------------------------------------------------

    def _json(
        self,
        method: str,
        path: str,
        params: Optional[Dict[str, Any]] = None,
        body: Optional[Dict[str, Any]] = None,
        headers: Optional[Dict[str, str]] = None,
        raw_body: Optional[bytes] = None,
    ) -> Any:
        """One JSON call; returns the envelope's ``data``."""
        data, _meta = self._json_page(
            method, path, params, body, headers, raw_body
        )
        return data

    def _json_page(
        self,
        method: str,
        path: str,
        params: Optional[Dict[str, Any]] = None,
        body: Optional[Dict[str, Any]] = None,
        headers: Optional[Dict[str, str]] = None,
        raw_body: Optional[bytes] = None,
    ) -> Tuple[Any, Dict[str, Any]]:
        """One JSON call; returns ``(data, meta)`` unwrapped from the
        ``{data, meta}`` envelope (a bare body is tolerated)."""
        request_headers = dict(headers or {})
        payload = raw_body
        if body is not None:
            payload = json.dumps(body).encode("utf-8")
            request_headers.setdefault("Content-Type", "application/json")
        status, response_headers, response_body = self._raw(
            method, path, params=params, headers=request_headers, body=payload
        )
        if status == _c.HTTP_STATUS_NO_CONTENT or not response_body:
            if status >= 400:
                raise _error_from(status, response_headers, response_body)
            return None, {}
        try:
            parsed = json.loads(response_body.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            raise OpenDriveError(
                status,
                "invalid_response",
                "server returned a non-JSON response",
                request_id=response_headers.get("x-request-id"),
            ) from None
        if status >= 400:
            raise _error_from(status, response_headers, response_body, parsed)
        if isinstance(parsed, dict) and "data" in parsed:
            meta = parsed.get("meta")
            return parsed["data"], meta if isinstance(meta, dict) else {}
        return parsed, {}

    def _raw(
        self,
        method: str,
        path: str,
        params: Optional[Dict[str, Any]] = None,
        headers: Optional[Dict[str, str]] = None,
        body: Optional[bytes] = None,
    ) -> Tuple[int, Dict[str, str], bytes]:
        """One HTTP call returning (status, lower-cased headers, body)
        without raising for HTTP error statuses — tus handling needs
        the raw 409. Network failures raise ``OpenDriveError``."""
        request = self._build_request(method, path, headers or {}, body, params)
        try:
            with self._open(request, timeout=self._timeout) as response:
                return (
                    response.status,
                    _lower_headers(response.headers),
                    response.read(),
                )
        except urllib.error.HTTPError as error:
            return error.code, _lower_headers(error.headers), error.read()
        except urllib.error.URLError as error:
            raise _network_error(error) from None

    def _build_request(
        self,
        method: str,
        path: str,
        headers: Dict[str, str],
        body: Optional[bytes],
        params: Optional[Dict[str, Any]] = None,
    ) -> urllib.request.Request:
        url = f"{self._base_url}{_c.API_PREFIX}{path}"
        if params:
            url += "?" + urllib.parse.urlencode(params)
        request_headers = {
            _c.API_KEY_HEADER: self._api_key,
            "Accept": "application/json",
            "User-Agent": _c.USER_AGENT,
        }
        request_headers.update(headers)
        return urllib.request.Request(
            url, data=body, headers=request_headers, method=method
        )


# ----------------------------------------------------------------------
# Helpers
# ----------------------------------------------------------------------


def _quote(segment: str) -> str:
    return urllib.parse.quote(str(segment), safe="")


def _query_params(**values: Any) -> Dict[str, Any]:
    return {key: value for key, value in values.items() if value is not None}


def _unwrap_key(data: Any, key: str) -> Dict[str, Any]:
    """``GET /me`` wraps the profile as ``{"user": {...}}`` and
    ``GET /storage/usage`` as ``{"storage": {...}}``; tolerate a flat
    body too."""
    if isinstance(data, dict) and isinstance(data.get(key), dict):
        return data[key]
    return data if isinstance(data, dict) else {}


def _b64(text: str) -> str:
    return base64.b64encode(text.encode("utf-8")).decode("ascii")


def _upload_id_from_location(location: str) -> str:
    path = urllib.parse.urlsplit(location).path
    segments = [part for part in path.split("/") if part]
    return urllib.parse.unquote(segments[-1]) if segments else ""


def _int_header(headers: Dict[str, str], name: str) -> Optional[int]:
    value = headers.get(name)
    if value is None:
        return None
    try:
        return int(value)
    except ValueError:
        return None


def _file_id_from_headers(headers: Dict[str, str]) -> Optional[str]:
    for name in _c.FILE_ID_HEADERS:
        value = headers.get(name)
        if value:
            return value
    return None


def _lower_headers(headers: Any) -> Dict[str, str]:
    if headers is None:
        return {}
    return {key.lower(): value for key, value in headers.items()}


def _error_from(
    status: int,
    headers: Dict[str, str],
    body: bytes,
    parsed: Any = None,
) -> OpenDriveError:
    """Build an ``OpenDriveError`` from an error response: the
    ``{error: {code, message, request_id, details}}`` envelope, a
    bare ``{code, message}`` body, or a status-derived fallback."""
    if parsed is None and body:
        try:
            parsed = json.loads(body.decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            parsed = None
    error: Dict[str, Any] = {}
    if isinstance(parsed, dict):
        if isinstance(parsed.get("error"), dict):
            error = parsed["error"]
        elif "code" in parsed:
            error = parsed
    code = error.get("code") or _code_for_status(status)
    message = error.get("message") or code
    return OpenDriveError(
        status=status,
        code=str(code),
        message=str(message),
        request_id=error.get("request_id") or headers.get("x-request-id"),
        details=error.get("details"),
    )


def _code_for_status(status: int) -> str:
    return {
        400: "bad_request",
        401: "unauthorized",
        403: "forbidden",
        404: "not_found",
        409: "conflict",
        413: "payload_too_large",
        422: "unprocessable_entity",
        429: "too_many_requests",
        503: "unavailable",
    }.get(status, "internal_error")


def _network_error(error: urllib.error.URLError) -> OpenDriveError:
    # The reason never contains the API key (it is a header, not part
    # of the URL), but keep the message generic anyway.
    return OpenDriveError(
        _c.NO_HTTP_STATUS,
        "network_error",
        f"could not reach the Open Drive server: {error.reason}",
    )


def _multipart_body(
    boundary: str,
    file_name: str,
    file_bytes: bytes,
    parent_id: Optional[str],
) -> bytes:
    """Build a ``multipart/form-data`` body by hand (stdlib only):
    an optional ``parent_id`` text field, then the ``file`` part."""
    # A quote or newline in the filename would break the header.
    safe_name = file_name.replace('"', "").replace("\r", "").replace("\n", "")
    content_type = (
        mimetypes.guess_type(safe_name)[0] or _c.FALLBACK_CONTENT_TYPE
    )
    parts: List[bytes] = []
    if parent_id is not None:
        parts.append(
            (
                f"--{boundary}\r\n"
                f'Content-Disposition: form-data; '
                f'name="{_c.MULTIPART_PARENT_ID_FIELD}"\r\n\r\n'
                f"{parent_id}\r\n"
            ).encode("utf-8")
        )
    parts.append(
        (
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; '
            f'name="{_c.MULTIPART_FILE_FIELD}"; filename="{safe_name}"\r\n'
            f"Content-Type: {content_type}\r\n\r\n"
        ).encode("utf-8")
    )
    parts.append(file_bytes)
    parts.append(f"\r\n--{boundary}--\r\n".encode("utf-8"))
    return b"".join(parts)
