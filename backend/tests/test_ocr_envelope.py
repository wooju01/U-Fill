from tests.conftest import assert_error, assert_ok


def test_envelope_extracts_names(client, auth_headers):
    files = {"image": ("envelope.jpg", b"fake-image", "image/jpeg")}
    body = assert_ok(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers))
    assert body["extracted_names"] == ["해열진통정 500mg (예시)", "항응고정 (예시)"]


def test_envelope_rejects_non_image(client, auth_headers):
    files = {"image": ("a.txt", b"hello", "text/plain")}
    assert_error(client.post("/api/v1/ocr/envelope", files=files, headers=auth_headers), 400, "INVALID_FILE")
