"""UUIDv7 생성 (시간순 정렬 식별자).

채팅 답 블록 조립 키로 쓴다. 저장·조회는 하이픈 없는 32자리 hex 고정길이로 한다
(`uuid.uuid4().hex`와 같은 형식 — 고정길이라 비교·인덱스가 빠르고, 앞 12자리가
밀리초 시각이라 시간순 정렬이 된다). 별도 DB 컬럼은 두지 않고 답의 extra(JSONB)에
블록과 함께 넣는다 (묶음 키는 답 메시지 번호라서).
"""

import os
import time


def uuid7hex() -> str:
    """UUIDv7를 32자리 hex 문자열로 돌려준다."""
    ts = int(time.time() * 1000) & 0xFFFFFFFFFFFF  # 48비트 밀리초 시각
    rand_a = int.from_bytes(os.urandom(2), "big") & 0x0FFF  # 12비트
    rand_b = int.from_bytes(os.urandom(8), "big") & 0x3FFFFFFFFFFFFFFF  # 62비트
    value = (ts << 80) | (0x7 << 76) | (rand_a << 64) | (0x2 << 62) | rand_b
    return f"{value:032x}"
