"""Typed result objects mirroring the Open Drive server DTOs.

Every ``from_dict`` is tolerant: unknown fields from a newer server
are kept in ``raw`` (the full original dict) instead of raising, and
missing optional fields default to ``None``. Timestamps are epoch
milliseconds (UTC) unless a field says otherwise — that is what the
server sends.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional


def _pick(data: Dict[str, Any], names: List[str]) -> Dict[str, Any]:
    """Copy only ``names`` present in ``data`` (tolerant DTO parsing)."""
    return {name: data[name] for name in names if name in data}


@dataclass
class Node:
    """One file or folder (the server's flat list-item DTO).

    ``kind`` is ``"file"`` or ``"folder"``. File-only fields
    (``folder_id``, ``mime_type``, ...) are ``None`` on folders and
    folder-only fields (``parent_id``, ``child_count``) are ``None``
    or ``0`` on files. ``version`` is the metadata version used as
    ``base_version`` for rename/move calls.
    """

    id: str
    kind: str
    name: str
    version: int = 0
    owner_id: Optional[str] = None
    # Folder fields.
    parent_id: Optional[str] = None
    child_count: int = 0
    # File fields.
    folder_id: Optional[str] = None
    size_bytes: Optional[int] = None
    mime_type: Optional[str] = None
    category: Optional[str] = None
    classification: Optional[str] = None
    current_version: Optional[int] = None
    checksum: Optional[str] = None
    thumbnail_url: Optional[str] = None
    thumbnail_status: Optional[str] = None
    # Shared fields.
    is_favorite: bool = False
    is_deleted: bool = False
    deleted_at: Optional[int] = None
    created_at: Optional[int] = None
    updated_at: Optional[int] = None
    #: The full DTO as received, including fields this SDK version
    #: does not model yet.
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @property
    def is_folder(self) -> bool:
        return self.kind == "folder"

    @property
    def is_file(self) -> bool:
        return self.kind == "file"

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "Node":
        fields = [
            "id", "kind", "name", "version", "owner_id", "parent_id",
            "child_count", "folder_id", "size_bytes", "mime_type",
            "category", "classification", "current_version", "checksum",
            "thumbnail_url", "thumbnail_status", "is_favorite",
            "is_deleted", "deleted_at", "created_at", "updated_at",
        ]
        values = _pick(data, fields)
        # Some single-item responses carry an empty kind; infer it
        # from the shape (files have folder_id, folders parent_id).
        if not values.get("kind"):
            values["kind"] = "file" if "folder_id" in data else "folder"
        return cls(raw=dict(data), **values)


@dataclass
class NodePage:
    """One page of a node listing; pass ``next_page_token`` back to
    ``list()`` for the next page (``None`` at the end)."""

    items: List[Node]
    next_page_token: Optional[str] = None


@dataclass
class ShareLink:
    """A created share link. ``token`` and ``url`` are returned only
    at creation time — store the URL if you need it later. ``url`` is
    absolute, built by the server from its configured public URL."""

    id: str
    token: str
    url: str
    role: str = "viewer"
    label: Optional[str] = None
    has_password: bool = False
    #: Expiry as epoch milliseconds, when set.
    expires_at: Optional[int] = None
    download_limit: Optional[int] = None
    hide_download: bool = False
    created_at: Optional[int] = None
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "ShareLink":
        fields = [
            "id", "token", "url", "role", "label", "has_password",
            "expires_at", "download_limit", "hide_download", "created_at",
        ]
        return cls(raw=dict(data), **_pick(data, fields))


@dataclass
class UploadResult:
    """A finished upload: the durable ``file_id`` exists only after
    the server processed the upload. ``upload_id`` is the tus session
    id, or ``None`` for zero-byte files (routed through multipart —
    see ``OpenDriveClient.upload_file``)."""

    file_id: str
    upload_id: Optional[str]
    name: str
    size: int


@dataclass
class UploadStatus:
    """Status of one tus upload session (``GET /uploads/{id}``)."""

    id: str
    status: str
    file_id: Optional[str] = None
    upload_length: Optional[int] = None
    upload_offset: Optional[int] = None
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "UploadStatus":
        fields = ["id", "status", "file_id", "upload_length", "upload_offset"]
        return cls(raw=dict(data), **_pick(data, fields))


@dataclass
class User:
    """The API key owner's profile (``GET /me``)."""

    id: str
    email: str
    display_name: str = ""
    role: str = ""
    quota_bytes: Optional[int] = None
    locale: Optional[str] = None
    theme: Optional[str] = None
    avatar_url: Optional[str] = None
    created_at: Optional[int] = None
    updated_at: Optional[int] = None
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "User":
        fields = [
            "id", "email", "display_name", "role", "quota_bytes",
            "locale", "theme", "avatar_url", "created_at", "updated_at",
        ]
        return cls(raw=dict(data), **_pick(data, fields))


@dataclass
class StorageUsage:
    """Storage usage (``GET /storage/usage``). ``total_bytes`` is the
    effective quota cap; ``by_category`` maps the stored category
    strings (``image`` / ``video`` / ``audio`` / ``other``) to bytes
    of current versions."""

    used_bytes: int = 0
    versions_bytes: int = 0
    total_bytes: int = 0
    by_category: Dict[str, int] = field(default_factory=dict)
    quota_user_editable: bool = False
    calculated_at: Optional[int] = None
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "StorageUsage":
        fields = [
            "used_bytes", "versions_bytes", "total_bytes", "by_category",
            "quota_user_editable", "calculated_at",
        ]
        return cls(raw=dict(data), **_pick(data, fields))


@dataclass
class SearchHit:
    """One search result (file or folder). ``name_highlight`` and
    ``excerpt`` carry the server's match markers for display."""

    id: str
    name: str
    kind: str = "file"
    folder_id: Optional[str] = None
    name_highlight: Optional[str] = None
    excerpt: Optional[str] = None
    category: Optional[str] = None
    mime: Optional[str] = None
    updated_at_ms: Optional[int] = None
    created_at_ms: Optional[int] = None
    indexed: bool = False
    score: Optional[float] = None
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "SearchHit":
        fields = [
            "id", "name", "kind", "folder_id", "name_highlight",
            "excerpt", "category", "mime", "updated_at_ms",
            "created_at_ms", "indexed", "score",
        ]
        return cls(raw=dict(data), **_pick(data, fields))


@dataclass
class SearchPage:
    """One page of search hits (``None`` token at the end)."""

    items: List[SearchHit]
    next_page_token: Optional[str] = None


@dataclass
class UploadToken:
    """A short-lived browser upload JWT minted with the API key
    (``POST /tokens/upload``). Hand ``token`` to the browser SDK —
    never the API key. ``expires_at`` is epoch **seconds**."""

    token: str
    expires_at: Optional[int] = None
    expires_in_secs: Optional[int] = None
    folder_id: Optional[str] = None
    operations: List[str] = field(default_factory=list)
    token_type: str = "Bearer"
    raw: Dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "UploadToken":
        fields = [
            "token", "expires_at", "expires_in_secs", "folder_id",
            "operations", "token_type",
        ]
        return cls(raw=dict(data), **_pick(data, fields))
