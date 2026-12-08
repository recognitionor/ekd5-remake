#!/bin/sh
# WASM 빌드 후 로컬 웹 서버 실행 (기본 포트 8080: PORT=3000 ./scripts/dev.sh)
set -e
cd "$(dirname "$0")/.."

# 다중 작업 환경 동기화: 추적 파일 변경이 없으면 시작 전 자동으로 최신 커밋 반영
if [ -d .git ] && git fetch origin main >/dev/null 2>&1; then
  if ! git merge-base --is-ancestor origin/main HEAD 2>/dev/null; then
    if [ -z "$(git status --porcelain --untracked-files=no)" ]; then
      echo "원격(origin/main) 최신 커밋을 자동 반영합니다 (git pull --ff-only)..."
      git pull --ff-only origin main
    else
      echo "경고: 원격(origin/main)에 새 커밋이 있으나 로컬 수정 사항이 있어 자동 pull 을 건너뛰었습니다." >&2
    fi
  fi
fi

if [ ! -f data/DATA.E5 ]; then
  echo "경고: data/DATA.E5 가 없습니다. 먼저 ./scripts/setup.sh 로 게임 자료를 준비해 주세요." >&2
fi

./scripts/build-web.sh
PORT="${PORT:-8080}"
echo ""
echo "로컬 개발 서버 시작 → http://localhost:$PORT"
echo "(종료하려면 Ctrl+C)"
exec python3 -m http.server -d web "$PORT"
