"""Khetm Python SDK — server-to-server client (stdlib only).

    from khetm import KhetmClient

    client = KhetmClient("https://khetm.example.com", api_key)
    result = client.upload_file("report.pdf")
    print(client.create_share_link(file_id=result.file_id).url)
"""

from .client import KhetmClient, ProgressCallback
from .constants import SDK_VERSION
from .errors import KhetmError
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

__version__ = SDK_VERSION

__all__ = [
    "KhetmClient",
    "KhetmError",
    "ProgressCallback",
    "Node",
    "NodePage",
    "SearchHit",
    "SearchPage",
    "ShareLink",
    "StorageUsage",
    "UploadResult",
    "UploadStatus",
    "UploadToken",
    "User",
    "__version__",
]
