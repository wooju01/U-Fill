"""DB 준비 스크립트 (표준 라이브러리만 사용).

네이티브 PostgreSQL이 있으면 그걸 쓰고, 없으면 Docker로 pgvector:pg18을 띄운다.
비밀번호는 로그에 남기지 않는다. 파괴적인 동작(drop/overwrite)은 하지 않는다.

사용법:
    python3 scripts/setup_db.py [--mode auto|native|docker] [--dry-run]
    python3 scripts/setup_db.py --check        # 상태만 확인하고 아무것도 바꾸지 않음
"""

from __future__ import annotations

import argparse
import os
import shutil
import socket
import subprocess
import sys
import time
from urllib.parse import unquote, urlparse

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_ENV = os.path.join(ROOT, "backend", ".env")
EXAMPLE_ENV = os.path.join(ROOT, "backend", ".env.example")

CONTAINER = "ufill-db"
IMAGE = "pgvector/pgvector:pg18"
VOLUME = "ufill-pgdata"
WAIT_SECONDS = 60


def parse_dotenv(path: str) -> dict:
    """`KEY=VALUE` 형식으로 읽는다. `export` 접두·주석·따옴표를 처리한다."""
    values: dict = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, _, value = line.partition("=")
            key = key.strip()
            if key.startswith("export "):
                key = key[len("export ") :]
            value = value.strip().strip("'").strip('"')
            values[key] = value
    return values


def parse_database_url(url: str) -> dict:
    """접속 문자열에서 host/port/user/password/dbname을 뽑는다."""
    scheme_split = url.split("://", 1)
    scheme = scheme_split[0].replace("+psycopg", "")
    parsed = urlparse(f"{scheme}://{scheme_split[1]}")
    return {
        "host": parsed.hostname or "localhost",
        "port": parsed.port or 5432,
        "user": unquote(parsed.username or ""),
        "password": unquote(parsed.password or "") if parsed.password else "",
        "dbname": (parsed.path or "/").lstrip("/"),
    }


def mask_password_in_url(url: str) -> str:
    """로그용: 접속 문자열의 비밀번호를 가린다."""
    head, sep, tail = url.partition("://")
    if not sep or "@" not in tail:
        return url
    creds, _, rest = tail.partition("@")
    if ":" not in creds:
        return url
    return f"{head}://{creds.split(':')[0]}:***@{rest}"


def tcp_open(host: str, port: int, timeout: float = 2.0) -> bool:
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def psql_url(url: str) -> str:
    """psql이 이해하는 scheme으로 바꾼다 (sqlalchemy용 +psycopg 제거)."""
    return url.replace("postgresql+psycopg://", "postgresql://", 1)


def build_docker_run(user: str, dbname: str, port: int) -> list:
    return [
        "docker", "run", "-d", "--name", CONTAINER, "--restart", "unless-stopped",
        "-e", f"POSTGRES_USER={user}", "-e", "POSTGRES_PASSWORD=${POSTGRES_PASSWORD}",
        "-e", f"POSTGRES_DB={dbname}",
        "-p", f"127.0.0.1:{port}:5432", "-v", f"{VOLUME}:/var/lib/postgresql",
        IMAGE,
    ]


def run(cmd: list, env: dict | None = None, dry_run: bool = False) -> subprocess.CompletedProcess:
    shown = [("***" if "PASSWORD=" in c and c.startswith("POSTGRES_PASSWORD=") else c) for c in cmd]
    print(f"$ {' '.join(shown)}")
    if dry_run:
        return subprocess.CompletedProcess(cmd, 0, "", "")
    merged = dict(os.environ)
    if env:
        merged.update(env)
    return subprocess.run(cmd, capture_output=True, text=True, env=merged)


def container_exists() -> bool:
    out = subprocess.run(
        ["docker", "ps", "-a", "--filter", f"name=^/{CONTAINER}$", "--format", "{{.Names}}"],
        capture_output=True, text=True,
    )
    return CONTAINER in out.stdout.split()


def wait_ready(user: str, dry_run: bool) -> bool:
    if dry_run:
        print(f"(dry-run) {WAIT_SECONDS}초까지 pg_isready 대기 생략")
        return True
    for _ in range(WAIT_SECONDS):
        ready = subprocess.run(
            ["docker", "exec", CONTAINER, "pg_isready", "-U", user],
            capture_output=True, text=True,
        )
        if ready.returncode == 0:
            return True
        time.sleep(1)
    return False


def ensure_vector_extension(connect_url: str, via_docker: bool, user: str, dry_run: bool) -> bool:
    """`vector` 확장을 만든다. 실패해도 치명적이지 않다 (alembic이 다시 시도)."""
    sql = "CREATE EXTENSION IF NOT EXISTS vector;"
    if via_docker:
        dbname = parse_database_url(connect_url)["dbname"]
        result = run(["docker", "exec", CONTAINER, "psql", "-U", user, "-d", dbname, "-c", sql],
                     dry_run=dry_run)
    elif shutil.which("psql"):
        result = run(["psql", psql_url(connect_url), "-c", sql], dry_run=dry_run)
    else:
        print("psql이 PATH에 없어 확장 확인을 건너뜁니다 (`alembic upgrade head`가 실행합니다).")
        return True
    if result.returncode != 0 and not dry_run:
        print(f"경고: vector 확장 생성 실패 (alembic이 다시 시도합니다): {result.stderr.strip()}")
        return False
    return True


def main(argv: list | None = None) -> int:
    parser = argparse.ArgumentParser(description="네이티브 PostgreSQL 우선, 없으면 Docker(pg18+pgvector)로 DB를 준비한다.")
    parser.add_argument("--env", default=DEFAULT_ENV, help="읽을 .env 경로")
    parser.add_argument("--mode", choices=("auto", "native", "docker"), default="auto")
    parser.add_argument("--check", action="store_true", help="상태만 확인")
    parser.add_argument("--dry-run", action="store_true", help="실행 없이 할 일만 출력")
    args = parser.parse_args(argv)

    env_path = args.env
    if not os.path.exists(env_path):
        if os.path.exists(EXAMPLE_ENV):
            print(f"{env_path}이 없어 {EXAMPLE_ENV} 기본값으로 판단합니다 (backend 실행 전 .env를 만드세요).")
            env_path = EXAMPLE_ENV
        else:
            print(f".env 없음: {env_path}", file=sys.stderr)
            return 2
    values = parse_dotenv(env_path)
    url = values.get("DATABASE_URL", "")
    if not url:
        print("DATABASE_URL이 .env에 없습니다.", file=sys.stderr)
        return 2
    info = parse_database_url(url)
    print(f"목표 DB: {mask_password_in_url(url)}")

    if tcp_open(info["host"], info["port"]):
        print("이미 DB가 응답합니다 — 네이티브(또는 기존 컨테이너)를 그대로 씁니다.")
        if args.check:
            return 0
        ok = ensure_vector_extension(url, via_docker=False, user=info["user"], dry_run=args.dry_run)
        return 0 if (ok or args.dry_run) else 1

    print(f"DB가 응답하지 않습니다 ({info['host']}:{info['port']}).")
    if args.check:
        return 1
    docker_ok = shutil.which("docker") is not None
    if args.mode == "native" or (not docker_ok and not args.dry_run):
        if args.mode == "native":
            print("native 모드라 Docker로 전환하지 않습니다. PostgreSQL 서비스를 시작하세요:")
        else:
            print("docker를 찾을 수 없어 자동 생성하지 않습니다. 직접 DB를 만드세요 (README '1. DB' 참고):")
        print("  macOS: brew services start postgresql@18")
        print("  Windows: EDB SQL Shell 또는 서비스에서 시작")
        return 1
    if not docker_ok:
        print("(dry-run) docker가 없어도 할 일을 출력합니다.")

    exists = container_exists() if docker_ok else False
    if exists:
        print(f"기존 컨테이너 {CONTAINER}를 시작합니다.")
    run(["docker", "start", CONTAINER] if exists else
        build_docker_run(info["user"], info["dbname"], info["port"]),
        env={"POSTGRES_PASSWORD": info["password"]}, dry_run=args.dry_run)
    if not wait_ready(info["user"], args.dry_run):
        print(f"{CONTAINER}가 {WAIT_SECONDS}초 안에 뜨지 않았습니다. 최근 로그:", file=sys.stderr)
        logs = subprocess.run(["docker", "logs", "--tail", "10", CONTAINER],
                              capture_output=True, text=True)
        print(logs.stdout + logs.stderr, file=sys.stderr)
        return 1
    ok = ensure_vector_extension(url, via_docker=True, user=info["user"], dry_run=args.dry_run)
    print("완료. 다음: `alembic upgrade head` → backend 실행 (README 참고).")
    return 0 if (ok or args.dry_run) else 1


if __name__ == "__main__":
    sys.exit(main())
