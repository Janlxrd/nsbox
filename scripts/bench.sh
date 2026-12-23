#!/bin/sh
set -eu

url=http://localhost:8060/eval
body='{"language": "python", "input": "print(1)"}'
request() { curl -sf -o /dev/null -H 'Content-Type: application/json' -d "$body" "$url"; }

docker restart nsbox > /dev/null
start=$(date +%s%N)
until request 2> /dev/null; do sleep 0.02; done
ready=$(date +%s%N)
memory=$(docker stats --no-stream --format '{{.MemUsage}}' nsbox)

runs=200
start_runs=$(date +%s%N)
seq "$runs" | xargs -P 8 -I{} curl -sf -o /dev/null -H 'Content-Type: application/json' -d "$body" "$url"
end_runs=$(date +%s%N)

echo "First result after restart: $(((ready - start) / 1000000)) ms"
echo "Memory after one run: $memory"
echo "Runs per second, 8 clients: $((runs * 1000000000 / (end_runs - start_runs)))"
