"""Open Drive Python SDK — server-to-server client (stdlib only).

    from open_drive import OpenDriveClient

    client = OpenDriveClient("https://drive.example.com", api_key)
    result = client.upload_file("report.pdf")
    print(client.create_share_link(file_id=result.file_id).url)
"""

from .client import OpenDriveClient, ProgressCallback
from .constants import SDK_VERSION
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

__version__ = SDK_VERSION

__all__ = [
    "OpenDriveClient",
    "OpenDriveError",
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
