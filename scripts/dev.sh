#!/bin/sh
# WASM 빌드 후 로컬 웹 서버 실행 (기본 포트 8080: PORT=3000 ./scripts/dev.sh)
set -e
cd "$(dirname "$0")/.."

if [ ! -f data/DATA.E5 ]; then
  echo "경고: data/DATA.E5 가 없습니다. 먼저 ./scripts/setup.sh 로 게임 자료를 준비해 주세요." >&2
fi

./scripts/build-web.sh
PORT="${PORT:-8080}"
echo ""
echo "로컬 개발 서버 시작 → http://localhost:$PORT"
echo "(종료하려면 Ctrl+C)"
exec python3 -m http.server -d web "$PORT"
