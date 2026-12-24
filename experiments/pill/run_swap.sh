#!/bin/bash
. "$PILL_WORK/env.sh"; E="$HOME/med/U-Fill/experiments/pill"; export PYTHONPATH=$E:$PYTHONPATH PYTHONDONTWRITEBYTECODE=1
while pgrep -f pill/run_read.sh >/dev/null; do sleep 2; done
llama-server --models-preset $PILL_WORK/swap.ini --models-max 1 --host 127.0.0.1 --port 8095 > $PILL_WORK/ex-swap.log 2>&1 & P=$!; trap 'kill $P 2>/dev/null' EXIT TERM INT
for i in $(seq 1 30); do curl -sf http://127.0.0.1:8095/health >/dev/null && break; sleep 1; done
$S/venv/bin/python $E/swap.py 8095 $PILL_WORK/crops/0674.jpg > $PILL_WORK/ex-swap.txt 2>&1; kill $P; wait $P 2>/dev/null
echo DONE
