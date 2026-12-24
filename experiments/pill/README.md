# 알약 인식 설계용 비교 시험
앱 코드는 부르기만 하고 고치지 않는다. 사진·모델·결과는 저장소에 넣지 않는다 (환경 변수 `PILL_WORK` 폴더에 둠).
- `prompts.py` 비교할 프롬프트, `read.py` 모델에 읽히기, `run_read.sh` 두 모델 차례로
- `make_dark.py` 어두운 사진·밝기 보정 사진 만들기 (opencv 필요), `swap.py` 모델 바꿔 올리는 시간
- `imprint_rules.py` 각인 규칙 비교 (DB 읽기 전용), `score_reads.py` 읽은 결과로 약 순위 계산
