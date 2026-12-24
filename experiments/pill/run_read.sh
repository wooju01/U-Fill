#!/bin/bash
# run_read.sh: 두 모델을 차례로 띄워 프롬프트 비교 + 어두운 사진 읽기
. "$PILL_WORK/env.sh"; E="$HOME/med/U-Fill/experiments/pill"; Y=$S/venv/bin/python; export PYTHONPATH=$E:$PYTHONPATH PYTHONDONTWRITEBYTECODE=1
P=; trap 'kill $P 2>/dev/null' EXIT TERM INT
up(){ llama-server -m $S/models/$1.gguf --mmproj $S/models/$1-mmproj.gguf -c 4096 -ub 256 -b 1024 --cache-ram 0 --no-warmup -ngl 99 --parallel 1 --jinja --image-min-tokens 64 --chat-template-kwargs '{"enable_thinking":false}' --host 127.0.0.1 --port 8097 --alias $1 > $PILL_WORK/ex-$1.log 2>&1 & P=$!
 for i in $(seq 1 90); do curl -sf http://127.0.0.1:8097/health >/dev/null && break; sleep 1; done; }
r(){ $Y $E/read.py $1 8097 $2 $PILL_WORK/$3 > $PILL_WORK/ex-$1-$3.jsonl 2>> $PILL_WORK/ex.err; }
: > $PILL_WORK/ex.err; rm -f $PILL_WORK/ex-*.jsonl
up qwen35; r qwen35 cur,p1,p1en crops; r qwen35 p1,p1en auto; r qwen35 cur dark; kill $P; wait $P 2>/dev/null
up olm; r olm cur,a,b crops; r olm a,b auto; r olm cur dark; kill $P; wait $P 2>/dev/null
echo DONE; tail -3 $PILL_WORK/ex.err
