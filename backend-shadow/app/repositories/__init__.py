"""저장소(Repository) 계층. DB 읽기·쓰기는 여기서만 한다.

services/는 저장소의 인터페이스(Protocol)만 알고, 실제 구현(메모리/SQL)은 dependencies.py가 고른다.
"""
