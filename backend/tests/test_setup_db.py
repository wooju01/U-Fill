"""scripts/setup_db.py 단위 테스트. DB·Docker 없이 순수 로직만 검증한다."""

import importlib.util
import socket
import threading

SETUP_DB = __import__("pathlib").Path(__file__).resolve().parents[2] / "scripts" / "setup_db.py"

_spec = importlib.util.spec_from_file_location("setup_db", SETUP_DB)
setup_db = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(setup_db)


def test_parse_database_url_psycopg_scheme():
    info = setup_db.parse_database_url("postgresql+psycopg://medic:change_me@localhost:5432/medic_ai")
    assert info == {"host": "localhost", "port": 5432, "user": "medic",
                    "password": "change_me", "dbname": "medic_ai"}


def test_parse_database_url_defaults_and_encoding():
    info = setup_db.parse_database_url("postgresql://u:p%40ss@db/x")
    assert (info["port"], info["password"]) == (5432, "p@ss")


def test_mask_password_in_url():
    masked = setup_db.mask_password_in_url("postgresql+psycopg://medic:change_me@localhost:5432/medic_ai")
    assert "change_me" not in masked and ":***@" in masked and "medic" in masked


def test_psql_url_strips_driver():
    assert setup_db.psql_url("postgresql+psycopg://a:b@c/d") == "postgresql://a:b@c/d"


def test_build_docker_run_pins_image_and_loopback():
    cmd = setup_db.build_docker_run("medic", "medic_ai", 5432)
    assert cmd[:2] == ["docker", "run"] and "pgvector/pgvector:pg18" in cmd
    assert "127.0.0.1:5432:5432" in cmd
    assert "ufill-pgdata:/var/lib/postgresql" in cmd  # PG18+ 마운트 경로
    assert not any("change_me" in c for c in cmd)  # 비밀번호는 env로만 전달


def test_parse_dotenv_quotes_and_export(tmp_path):
    env = tmp_path / ".env"
    env.write_text("export A=1\n# 주석\nB='a b'\nC=\"c\"\n", encoding="utf-8")
    assert setup_db.parse_dotenv(str(env)) == {"A": "1", "B": "a b", "C": "c"}


def test_tcp_open_true_and_false():
    server = socket.socket()
    server.bind(("127.0.0.1", 0))
    server.listen(1)
    port = server.getsockname()[1]
    stop = threading.Event()

    def _accept():
        while not stop.is_set():
            try:
                conn, _ = server.accept()
                conn.close()
            except OSError:
                break

    thread = threading.Thread(target=_accept, daemon=True)
    thread.start()
    try:
        assert setup_db.tcp_open("127.0.0.1", port) is True
    finally:
        stop.set()
        server.close()
    assert setup_db.tcp_open("127.0.0.1", port) is False
