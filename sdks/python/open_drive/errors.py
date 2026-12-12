"""Error type raised by every Open Drive SDK call."""

from __future__ import annotations

from typing import Any, Optional


class OpenDriveError(Exception):
    """An Open Drive API failure.

    Attributes:
        status: HTTP status code, or ``0`` when no HTTP response was
            received (network error, upload poll timeout, ...).
        code: Stable machine-readable error code from the server's
            error envelope (e.g. ``"not_found"``,
            ``"validation_failed"``), or an SDK-side code such as
            ``"network_error"`` / ``"upload_timeout"``.
        message: Human-readable detail. Never contains the API key.
        request_id: The server's ``X-Request-Id`` for this call, when
            known — quote it when reporting a server-side problem.
        details: Optional structured detail from the error envelope
            (present for ``validation_failed``).
    """

    def __init__(
        self,
        status: int,
        code: str,
        message: str,
        request_id: Optional[str] = None,
        details: Optional[Any] = None,
    ) -> None:
        super().__init__(message)
        self.status = status
        self.code = code
        self.message = message
        self.request_id = request_id
        self.details = details

    def __str__(self) -> str:
        text = f"Open Drive error {self.status} ({self.code}): {self.message}"
        if self.request_id:
            text += f" [request_id={self.request_id}]"
        return text

    def __repr__(self) -> str:
        return (
            f"OpenDriveError(status={self.status!r}, code={self.code!r}, "
            f"message={self.message!r}, request_id={self.request_id!r})"
        )
