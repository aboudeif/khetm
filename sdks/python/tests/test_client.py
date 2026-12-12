"""SDK tests against a stub Open Drive server (stdlib http.server).

Run from the repository root:

    PYTHONPATH=sdks/python python3 -m unittest discover -s sdks/python/tests -v

(or from sdks/python:  python3 -m unittest discover -v)
"""

import base64
import json
import tempfile
import threading
import unittest
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from open_drive import OpenDriveClient, OpenDriveError

API_KEY = "test-api-key-not-a-real-secret"
REQUEST_ID = "req-test-1"


class RecordedRequest:
    def __init__(self, method, path, headers, body):
        self.method = method
        self.path = path  # path + query, as sent
        self.headers = {k.lower(): v for k, v in headers.items()}
        self.body = body

    @property
    def pathname(self):
        return urllib.parse.urlsplit(self.path).path

    @property
    def query(self):
        return dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(self.path).query))

    def json_body(self):
        return json.loads(self.body.decode("utf-8"))


class StubHandler(BaseHTTPRequestHandler):
    """Routes are (method, pathname) -> fn(request) -> (status, headers, body).
    A handler may be a list, consumed one response per call."""

    routes = {}
    requests = []

    def log_message(self, *args):  # keep test output clean
        pass

    def _handle(self, method):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        request = RecordedRequest(method, self.path, self.headers, body)
        StubHandler.requests.append(request)
        handler = StubHandler.routes.get((method, request.pathname))
        if isinstance(handler, list):
            handler = handler.pop(0) if handler else None
        if handler is None:
            status, headers, payload = 404, {}, envelope_error("not_found")
        else:
            status, headers, payload = handler(request)
        if isinstance(payload, (dict, list)):
            payload = json.dumps(payload).encode("utf-8")
            headers.setdefault("Content-Type", "application/json")
        headers.setdefault("X-Request-Id", REQUEST_ID)
        self.send_response(status)
        for key, value in headers.items():
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        if method != "HEAD":
            self.wfile.write(payload)

    def do_GET(self):
        self._handle("GET")

    def do_POST(self):
        self._handle("POST")

    def do_PATCH(self):
        self._handle("PATCH")

    def do_DELETE(self):
        self._handle("DELETE")

    def do_HEAD(self):
        self._handle("HEAD")


def envelope(data, meta=None):
    return {"data": data, "meta": {"request_id": REQUEST_ID, **(meta or {})}}


def envelope_error(code, message=None):
    return {
        "error": {
            "code": code,
            "message": message or code,
            "request_id": REQUEST_ID,
        }
    }


def file_dto(**overrides):
    dto = {
        "id": "file-1",
        "kind": "file",
        "folder_id": "root-1",
        "owner_id": "user-1",
        "name": "report.pdf",
        "mime_type": "application/pdf",
        "category": "other",
        "size_bytes": 10,
        "version": 3,
        "current_version": 1,
        "is_favorite": False,
        "is_deleted": False,
        "created_at": 1700000000000,
        "updated_at": 1700000001000,
        "some_future_field": "tolerated",
    }
    dto.update(overrides)
    return dto


class ClientTestCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), StubHandler)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.base_url = f"http://127.0.0.1:{cls.server.server_address[1]}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self):
        StubHandler.routes = {}
        StubHandler.requests = []
        self.client = OpenDriveClient(self.base_url, API_KEY)

    def route(self, method, pathname, handler):
        StubHandler.routes[(method, pathname)] = handler

    def last_request(self):
        return StubHandler.requests[-1]

    def assert_api_key_sent(self, request):
        self.assertEqual(request.headers.get("x-api-key"), API_KEY)


class TestIdentityAndNodes(ClientTestCase):
    def test_me_unwraps_user_and_sends_api_key(self):
        self.route(
            "GET",
            "/api/v1/me",
            lambda req: (
                200,
                {},
                envelope(
                    {
                        "user": {
                            "id": "user-1",
                            "email": "a@example.com",
                            "display_name": "A",
                            "role": "admin",
                            "locale": "en",
                            "theme": "light",
                        }
                    }
                ),
            ),
        )
        user = self.client.me()
        self.assertEqual(user.id, "user-1")
        self.assertEqual(user.email, "a@example.com")
        self.assert_api_key_sent(self.last_request())

    def test_storage_usage_unwraps_storage(self):
        self.route(
            "GET",
            "/api/v1/storage/usage",
            lambda req: (
                200,
                {},
                envelope(
                    {
                        "storage": {
                            "used_bytes": 100,
                            "versions_bytes": 5,
                            "total_bytes": 1000,
                            "by_category": {"image": 40, "other": 60},
                            "quota_user_editable": True,
                            "calculated_at": 1700000000000,
                        }
                    }
                ),
            ),
        )
        usage = self.client.storage_usage()
        self.assertEqual(usage.used_bytes, 100)
        self.assertEqual(usage.total_bytes, 1000)
        self.assertEqual(usage.by_category["image"], 40)

    def test_list_pagination_and_query_params(self):
        def handler(req):
            return (
                200,
                {},
                envelope(
                    [file_dto(), file_dto(id="folder-1", kind="folder",
                                           name="Docs", parent_id=None,
                                           child_count=2)],
                    meta={"next_page_token": "tok-2", "page_size": 2},
                ),
            )

        self.route("GET", "/api/v1/nodes", handler)
        page = self.client.list(
            parent_id="folder-9", sort="name", order="asc", page_size=2
        )
        self.assertEqual([item.id for item in page.items], ["file-1", "folder-1"])
        self.assertTrue(page.items[0].is_file)
        self.assertTrue(page.items[1].is_folder)
        self.assertEqual(page.next_page_token, "tok-2")
        request = self.last_request()
        self.assertEqual(
            request.query,
            {
                "parent_id": "folder-9",
                "sort": "name",
                "order": "asc",
                "page_size": "2",
            },
        )
        self.assert_api_key_sent(request)

    def test_get_node_and_delete_node(self):
        self.route(
            "GET", "/api/v1/nodes/file-1",
            lambda req: (200, {}, envelope(file_dto())),
        )
        node = self.client.get_node("file-1")
        self.assertEqual(node.name, "report.pdf")
        self.assertEqual(node.raw["some_future_field"], "tolerated")

        self.route(
            "DELETE", "/api/v1/nodes/file-1", lambda req: (204, {}, b"")
        )
        self.assertIsNone(self.client.delete_node("file-1"))
        self.assertEqual(self.last_request().method, "DELETE")

    def test_create_folder_sends_kind_discriminator(self):
        def handler(req):
            return (
                201,
                {},
                envelope(
                    {
                        "id": "folder-2",
                        "kind": "folder",
                        "name": "Docs",
                        "parent_id": "folder-9",
                        "owner_id": "user-1",
                        "version": 1,
                        "child_count": 0,
                        "size_bytes": 0,
                        "is_deleted": False,
                        "created_at": 1,
                        "updated_at": 1,
                    }
                ),
            )

        self.route("POST", "/api/v1/folders", handler)
        folder = self.client.create_folder("Docs", parent_id="folder-9")
        self.assertTrue(folder.is_folder)
        self.assertEqual(
            self.last_request().json_body(),
            {"kind": "folder", "name": "Docs", "parent_id": "folder-9"},
        )

    def test_search(self):
        self.route(
            "GET",
            "/api/v1/search",
            lambda req: (
                200,
                {},
                envelope(
                    [
                        {
                            "id": "file-1",
                            "folder_id": "root-1",
                            "name": "report.pdf",
                            "name_highlight": "report.pdf",
                            "excerpt": "quarterly report",
                            "category": "other",
                            "kind": "file",
                            "indexed": True,
                            "score": -1.5,
                        }
                    ],
                    meta={"next_page_token": None},
                ),
            ),
        )
        page = self.client.search("report", page_size=10)
        self.assertEqual(page.items[0].excerpt, "quarterly report")
        self.assertIsNone(page.next_page_token)
        self.assertEqual(self.last_request().query, {"q": "report", "page_size": "10"})

    def test_error_mapping_and_no_key_leak(self):
        self.route(
            "GET",
            "/api/v1/nodes/missing",
            lambda req: (404, {}, envelope_error("not_found", "no such node")),
        )
        with self.assertRaises(OpenDriveError) as caught:
            self.client.get_node("missing")
        error = caught.exception
        self.assertEqual(error.status, 404)
        self.assertEqual(error.code, "not_found")
        self.assertEqual(error.message, "no such node")
        self.assertEqual(error.request_id, REQUEST_ID)
        self.assertNotIn(API_KEY, str(error))
        self.assertNotIn(API_KEY, repr(self.client))


class TestSharesAndTokens(ClientTestCase):
    def test_create_share_link_body_and_response(self):
        def handler(req):
            return (
                200,
                {},
                envelope(
                    {
                        "id": "share-1",
                        "token": "tok123",
                        "url": "https://drive.example.com/s/tok123",
                        "role": "viewer",
                        "label": "For review",
                        "has_password": True,
                        "expires_at": 1700003600000,
                        "download_limit": 5,
                        "hide_download": False,
                        "created_at": 1700000000000,
                    }
                ),
            )

        self.route("POST", "/api/v1/shares", handler)
        link = self.client.create_share_link(
            file_id="file-1",
            password="s3cret-share-password",
            expires_at=1700003600000,
            download_limit=5,
            label="For review",
        )
        self.assertEqual(link.url, "https://drive.example.com/s/tok123")
        self.assertTrue(link.has_password)
        self.assertEqual(
            self.last_request().json_body(),
            {
                "file_id": "file-1",
                "role": "viewer",
                "password": "s3cret-share-password",
                "expires_at": 1700003600000,
                "download_limit": 5,
                "label": "For review",
                "hide_download": False,
            },
        )

    def test_create_share_link_requires_exactly_one_target(self):
        with self.assertRaises(ValueError):
            self.client.create_share_link()
        with self.assertRaises(ValueError):
            self.client.create_share_link(file_id="f", folder_id="d")

    def test_create_upload_token(self):
        self.route(
            "POST",
            "/api/v1/tokens/upload",
            lambda req: (
                200,
                {},
                envelope(
                    {
                        "token": "jwt-value",
                        "token_type": "Bearer",
                        "expires_at": 1700003600,
                        "expires_in_secs": 3600,
                        "folder_id": "folder-9",
                        "operations": ["upload"],
                    }
                ),
            ),
        )
        token = self.client.create_upload_token("folder-9", lifetime_secs=3600)
        self.assertEqual(token.token, "jwt-value")
        self.assertEqual(token.operations, ["upload"])
        self.assertEqual(
            self.last_request().json_body(),
            {"folder_id": "folder-9", "lifetime_secs": 3600},
        )


class TestTusUpload(ClientTestCase):
    def make_file(self, data: bytes, name="hello.txt") -> Path:
        directory = tempfile.mkdtemp()
        path = Path(directory) / name
        path.write_bytes(data)
        return path

    def test_tus_create_chunks_and_poll(self):
        data = b"0123456789"  # 10 bytes, chunk_size=4 -> 3 PATCHes
        offsets = []

        def create(req):
            # Location on a DIFFERENT host (server public URL): the SDK
            # must take only the id and keep using its base URL.
            return (
                201,
                {"Location": "https://public.example.com/api/v1/uploads/up-1",
                 "Upload-Offset": "0"},
                b"",
            )

        def patch(req):
            offset = int(req.headers["upload-offset"])
            offsets.append((offset, req.body))
            return 204, {"Upload-Offset": str(offset + len(req.body))}, b""

        statuses = [
            lambda req: (200, {}, envelope(
                {"id": "up-1", "status": "processing", "file_id": None,
                 "upload_length": 10, "upload_offset": 10})),
            lambda req: (200, {}, envelope(
                {"id": "up-1", "status": "completed", "file_id": "file-9",
                 "upload_length": 10, "upload_offset": 10})),
        ]
        self.route("POST", "/api/v1/uploads", create)
        self.route("PATCH", "/api/v1/uploads/up-1", patch)
        self.route("GET", "/api/v1/uploads/up-1", statuses)

        progress = []
        result = self.client.upload_file(
            self.make_file(data),
            parent_id="folder-9",
            progress=lambda loaded, total: progress.append((loaded, total)),
            chunk_size=4,
            poll_interval=0,
        )
        self.assertEqual(result.file_id, "file-9")
        self.assertEqual(result.upload_id, "up-1")
        self.assertEqual(result.size, 10)
        self.assertEqual(
            offsets, [(0, b"0123"), (4, b"4567"), (8, b"89")]
        )
        self.assertEqual(progress, [(4, 10), (8, 10), (10, 10)])

        create_request = StubHandler.requests[0]
        self.assertEqual(create_request.headers["tus-resumable"], "1.0.0")
        self.assertEqual(create_request.headers["upload-length"], "10")
        self.assert_api_key_sent(create_request)
        metadata = dict(
            part.split(" ", 1)
            for part in create_request.headers["upload-metadata"].split(",")
        )
        self.assertEqual(
            base64.b64decode(metadata["filename"]).decode(), "hello.txt"
        )
        self.assertEqual(
            base64.b64decode(metadata["parent_id"]).decode(), "folder-9"
        )
        patch_request = StubHandler.requests[1]
        self.assertEqual(
            patch_request.headers["content-type"],
            "application/offset+octet-stream",
        )

    def test_tus_409_resume_via_head(self):
        data = b"0123456789"
        patch_bodies = []

        self.route(
            "POST", "/api/v1/uploads",
            lambda req: (201, {"Location": "/api/v1/uploads/up-2",
                               "Upload-Offset": "0"}, b""),
        )

        def patch(req):
            offset = int(req.headers["upload-offset"])
            patch_bodies.append((offset, req.body))
            if offset == 0:
                # Server already holds 4 bytes (e.g. a retried chunk).
                return 409, {}, envelope_error("offset_mismatch")
            return (
                204,
                {"Upload-Offset": str(offset + len(req.body)),
                 "X-File-Id": "file-10"},
                b"",
            )

        self.route("PATCH", "/api/v1/uploads/up-2", patch)
        self.route(
            "HEAD", "/api/v1/uploads/up-2",
            lambda req: (200, {"Upload-Offset": "4",
                               "Upload-Length": "10"}, b""),
        )
        result = self.client.upload_file(
            self.make_file(data), chunk_size=64, poll_interval=0
        )
        # X-File-Id on the final PATCH: no status poll needed.
        self.assertEqual(result.file_id, "file-10")
        self.assertEqual(patch_bodies, [(0, data), (4, b"456789")])
        methods = [r.method for r in StubHandler.requests]
        self.assertEqual(methods, ["POST", "PATCH", "HEAD", "PATCH"])

    def test_tus_failed_processing_raises(self):
        self.route(
            "POST", "/api/v1/uploads",
            lambda req: (201, {"Location": "/api/v1/uploads/up-3"}, b""),
        )
        self.route(
            "PATCH", "/api/v1/uploads/up-3",
            lambda req: (204, {"Upload-Offset": "3"}, b""),
        )
        self.route(
            "GET", "/api/v1/uploads/up-3",
            lambda req: (200, {}, envelope(
                {"id": "up-3", "status": "failed", "file_id": None,
                 "upload_length": 3, "upload_offset": 3})),
        )
        with self.assertRaises(OpenDriveError) as caught:
            self.client.upload_file(self.make_file(b"abc"), poll_interval=0)
        self.assertEqual(caught.exception.code, "upload_failed")

    def test_tus_empty_file_uses_multipart_fallback(self):
        # The server's tus cannot finalise a zero-byte upload (verified
        # against the real server), so upload_file must not start a tus
        # session for one — it goes through POST /files instead.
        seen = []

        def handler(req):
            seen.append(req.path)
            return 201, {}, envelope(file_dto(name="empty.txt", size_bytes=0))

        self.route("POST", "/api/v1/files", handler)
        result = self.client.upload_file(
            self.make_file(b"", name="empty.txt"), poll_interval=0
        )
        self.assertEqual(seen, ["/api/v1/files"])
        self.assertIsNone(result.upload_id)
        self.assertEqual(result.size, 0)


class TestMultipartAndDownload(ClientTestCase):
    def test_upload_small_multipart_shape(self):
        def handler(req):
            return 201, {}, envelope(file_dto(name="notes.txt", size_bytes=5))

        self.route("POST", "/api/v1/files", handler)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "notes.txt"
            path.write_bytes(b"hello")
            node = self.client.upload_small(path, parent_id="folder-9")
        self.assertEqual(node.name, "notes.txt")
        request = self.last_request()
        content_type = request.headers["content-type"]
        self.assertTrue(content_type.startswith("multipart/form-data; boundary="))
        boundary = content_type.split("boundary=", 1)[1]
        body = request.body
        self.assertIn(f"--{boundary}\r\n".encode(), body)
        self.assertIn(b'name="parent_id"\r\n\r\nfolder-9\r\n', body)
        self.assertIn(b'name="file"; filename="notes.txt"', body)
        self.assertIn(b"Content-Type: text/plain", body)
        self.assertIn(b"\r\n\r\nhello\r\n", body)
        self.assertTrue(body.endswith(f"--{boundary}--\r\n".encode()))
        self.assert_api_key_sent(request)

    def test_download_bytes_and_to_file(self):
        payload = b"file-bytes-here"
        self.route(
            "GET", "/api/v1/files/file-1/download",
            lambda req: (200, {"Content-Type": "application/pdf",
                               "Content-Disposition": 'attachment; filename="report.pdf"'},
                         payload),
        )
        self.assertEqual(self.client.download("file-1"), payload)
        with tempfile.TemporaryDirectory() as directory:
            destination = Path(directory) / "out.pdf"
            returned = self.client.download_to_file("file-1", destination)
            self.assertEqual(returned, destination)
            self.assertEqual(destination.read_bytes(), payload)

    def test_download_error_envelope(self):
        self.route(
            "GET", "/api/v1/files/nope/download",
            lambda req: (404, {}, envelope_error("not_found")),
        )
        with self.assertRaises(OpenDriveError) as caught:
            self.client.download("nope")
        self.assertEqual(caught.exception.status, 404)
        self.assertEqual(caught.exception.code, "not_found")


class FakeResponse:
    def __init__(self, status, payload):
        self.status = status
        self.headers = {"X-Request-Id": REQUEST_ID,
                        "Content-Type": "application/json"}
        self._body = json.dumps(payload).encode("utf-8")

    def read(self, size=-1):
        if size is None or size < 0:
            body, self._body = self._body, b""
            return body
        body, self._body = self._body[:size], self._body[size:]
        return body

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


class TestInjectableTransport(unittest.TestCase):
    def test_opener_is_used_and_base_url_suffix_tolerated(self):
        seen = []

        def fake_opener(request, timeout=None):
            seen.append(request)
            return FakeResponse(
                200, envelope({"user": {"id": "u1", "email": "e@x.io"}})
            )

        client = OpenDriveClient(
            "https://drive.example.com/api/v1/", API_KEY, opener=fake_opener
        )
        user = client.me()
        self.assertEqual(user.id, "u1")
        self.assertEqual(
            seen[0].full_url, "https://drive.example.com/api/v1/me"
        )
        self.assertEqual(seen[0].get_header("X-api-key"), API_KEY)

    def test_constructor_validation(self):
        with self.assertRaises(ValueError):
            OpenDriveClient("", API_KEY)
        with self.assertRaises(ValueError):
            OpenDriveClient("https://drive.example.com", "")


if __name__ == "__main__":
    unittest.main()
