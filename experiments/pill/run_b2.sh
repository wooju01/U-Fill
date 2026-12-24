#!/bin/bash
# run_b2.sh: olmOCR로 2-B에 "추측하지 마"를 더한 프롬프트(b2)만 다시 읽기
. "$PILL_WORK/env.sh"; E="$HOME/med/U-Fill/experiments/pill"; Y=$S/venv/bin/python; export PYTHONPATH=$E:$PYTHONPATH PYTHONDONTWRITEBYTECODE=1
P=; trap 'kill $P 2>/dev/null' EXIT TERM INT
llama-server -m $S/models/olm.gguf --mmproj $S/models/olm-mmproj.gguf -c 4096 -ub 256 -b 1024 --cache-ram 0 --no-warmup -ngl 99 --parallel 1 --jinja --image-min-tokens 64 --chat-template-kwargs '{"enable_thinking":false}' --host 127.0.0.1 --port 8097 --alias olm > $PILL_WORK/ex-b2.log 2>&1 & P=$!
for i in $(seq 1 90); do curl -sf http://127.0.0.1:8097/health >/dev/null && break; sleep 1; done
for f in crops auto; do $Y $E/read.py olm 8097 b2 $PILL_WORK/$f > $PILL_WORK/ex-olm-b2-$f.jsonl 2>> $PILL_WORK/ex-b2.err; done
kill $P; wait $P 2>/dev/null; echo DONE
