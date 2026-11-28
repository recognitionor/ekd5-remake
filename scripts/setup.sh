#!/bin/sh
# 새 컴퓨터에서 git clone 직후 개발·실행·배포 환경을 한 번에 준비하는 스크립트.
#
# 사용법:
#   ./scripts/setup.sh                                   # 대화형 (배포 서버에서 data/ 받기 추천)
#   ./scripts/setup.sh --from-server                     # 배포된 비공개 Pages에서 data/ 자동 복원
#   ./scripts/setup.sh --from-disk "<설치 폴더>" [CD.ccd] # 원작 설치 폴더(+선택 CD)에서 직접 추출
#   ./scripts/setup.sh --skip-data                       # 도구·빌드·배포 설정만 먼저 준비
set -e
cd "$(dirname "$0")/.."

MODE="auto"
DISK_DIR=""
CD_FILE=""

while [ $# -gt 0 ]; do
  case "$1" in
    --from-server)
      MODE="server"
      shift
      ;;
    --from-disk)
      MODE="disk"
      DISK_DIR="${2:-}"
      if [ -z "$DISK_DIR" ]; then
        echo "오류: --from-disk 뒤에 원작 설치 폴더 경로를 지정해 주세요." >&2
        exit 1
      fi
      shift 2
      if [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; then
        CD_FILE="$1"
        shift
      fi
      ;;
    --skip-data)
      MODE="skip"
      shift
      ;;
    -h|--help)
      sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "알 수 없는 옵션: $1 (--help 참고)" >&2
      exit 1
      ;;
  esac
done

echo "=== [1/4] 필수 개발 도구 점검 ==="
if ! command -v python3 >/dev/null 2>&1; then
  echo "오류: python3 가 필요합니다. 먼저 Python 3를 설치해 주세요." >&2
  exit 1
fi
echo "  ✓ python3: $(python3 --version 2>&1)"

. "$HOME/.cargo/env" 2>/dev/null || true
if ! command -v cargo >/dev/null 2>&1; then
  echo "  ! Rust (cargo/rustup) 가 설치되어 있지 않습니다."
  if [ "${EKD5_AUTO_INSTALL:-0}" = "1" ]; then
    INSTALL_RUST="y"
  elif [ -t 0 ]; then
    printf "지금 rustup 으로 Rust를 자동 설치할까요? [Y/n]: "
    read -r INSTALL_RUST
  else
    INSTALL_RUST="n"
  fi
  case "${INSTALL_RUST:-y}" in
    y|Y|"")
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
      . "$HOME/.cargo/env"
      ;;
    *)
      echo "https://rustup.rs 에서 Rust 설치 후 다시 실행해 주세요." >&2
      exit 1
      ;;
  esac
fi
echo "  ✓ rustc: $(rustc --version)"

if command -v rustup >/dev/null 2>&1; then
  if ! rustup target list --installed | grep -q '^wasm32-unknown-unknown$'; then
    echo "  → wasm32-unknown-unknown 타깃 추가 중..."
    rustup target add wasm32-unknown-unknown
  fi
  echo "  ✓ wasm32-unknown-unknown 타깃 준비됨"
fi

if [ -s "$HOME/.nvm/nvm.sh" ]; then
  . "$HOME/.nvm/nvm.sh" 2>/dev/null || true
fi
if command -v wrangler >/dev/null 2>&1; then
  echo "  ✓ wrangler: $(wrangler --version 2>&1 | head -n 1)"
elif command -v npx >/dev/null 2>&1; then
  echo "  ✓ node/npx 확인됨 (배포 시 npx wrangler 사용 가능 — 최초 1회 'npx wrangler login' 필요)"
else
  echo "  ! 참고: Node.js / wrangler 가 없습니다. 로컬 실행·빌드는 가능하며, 웹 배포 시에만 Node.js 가 필요합니다."
fi

echo ""
echo "=== [2/4] CLI 도구 및 WASM 엔진 빌드 ==="
cargo build --release -p ekd5-cli
./scripts/build-web.sh

echo ""
echo "=== [3/4] 게임 자료(data/) 및 배포 폴더(deploy/) 준비 ==="
if [ -f data/DATA.E5 ] && [ "$MODE" = "auto" ]; then
  echo "  ✓ 기존 data/ 폴더가 이미 준비되어 있습니다."
elif [ "$MODE" = "skip" ]; then
  echo "  → --skip-data 지정됨: data/ 복원을 건너뜁니다."
elif [ "$MODE" = "server" ]; then
  python3 scripts/pull-data.py
elif [ "$MODE" = "disk" ]; then
  ./target/release/ekd5 extract "$DISK_DIR" data
  if [ -n "$CD_FILE" ]; then
    python3 -I scripts/extract-cd.py "$CD_FILE" data
  fi
else
  if [ -n "${EKD5_SITE_URL:-}" ] || [ -f LOCAL.md ]; then
    python3 scripts/pull-data.py
  elif [ -t 0 ]; then
    echo "게임 자료(data/)는 저작권 보호를 위해 Git에 포함되지 않습니다."
    echo "복원 방법을 선택해 주세요:"
    echo "  1) 기존에 배포해 둔 내 비공개 사이트(Cloudflare Pages)에서 바로 내려받기 [추천 — CD/설치본 불필요]"
    echo "  2) 이 컴퓨터에 있는 원작 《삼국지 조조전》 설치 폴더에서 추출하기"
    echo "  3) 나중에 준비하기 (건너뛰기)"
    printf "선택 [1/2/3, 기본 1]: "
    read -r CHOICE
    case "${CHOICE:-1}" in
      1)
        python3 scripts/pull-data.py
        ;;
      2)
        printf "원작 조조전 설치 폴더 경로: "
        read -r SRC_DIR
        ./target/release/ekd5 extract "$SRC_DIR" data
        printf "(선택) CD 이미지(.ccd) 경로 (없으면 Enter): "
        read -r SRC_CD
        if [ -n "$SRC_CD" ]; then
          python3 -I scripts/extract-cd.py "$SRC_CD" data
        fi
        ;;
      *)
        echo "  → data/ 준비를 건너뛰었습니다. 나중에 ./scripts/setup.sh 를 다시 실행하세요."
        ;;
    esac
  else
    echo "  ! 비대화형 실행이며 data/ 가 없습니다. EKD5_SITE_URL / EKD5_PASSWORD 설정 후 python3 scripts/pull-data.py 를 실행하세요."
  fi
fi

# PWA 아이콘이 없을 때(디스크 직접 추출 등) 제목 화면에서 자동 생성 (macOS sips 지원 시)
if [ -f data/DATA.E5 ] && [ ! -f data/icon-192.png ] && command -v sips >/dev/null 2>&1; then
  TMP_ICON_DIR=$(mktemp -d)
  ./target/release/ekd5 shots data "$TMP_ICON_DIR" 40 40 >/dev/null 2>&1 || true
  if [ -f "$TMP_ICON_DIR/t00040.png" ]; then
    sips -c 345 345 --cropOffset 20 150 "$TMP_ICON_DIR/t00040.png" --out "$TMP_ICON_DIR/crop.png" >/dev/null 2>&1
    for SZ in 180 192 512; do
      sips -z "$SZ" "$SZ" "$TMP_ICON_DIR/crop.png" --out "data/icon-$SZ.png" >/dev/null 2>&1
    done
    echo "  ✓ PWA 아이콘 생성 완료 (data/icon-180·192·512.png)"
  fi
  rm -rf "$TMP_ICON_DIR"
fi

# gitignore 처리된 deploy/ 기본 구조 자동 생성
mkdir -p deploy/functions deploy/public
cp scripts/pages-functions/_middleware.js deploy/functions/_middleware.js
if [ ! -f deploy/wrangler.toml ]; then
  PROJ="${EKD5_PAGES_PROJECT:-}"
  if [ -z "$PROJ" ] && [ -f LOCAL.md ]; then
    PROJ=$(python3 -c '
import re
s = open("LOCAL.md", encoding="utf-8", errors="ignore").read()
m = re.search(r"EKD5_PAGES_PROJECT\s*=\s*([a-z0-9-]+)", s) or re.search(r"https?://(?:[a-z0-9]+\.)?([a-z0-9-]+)\.pages\.dev", s)
if m: print(m.group(1))
')
  fi
  if [ -n "$PROJ" ]; then
    sed "s/your-pages-project/$PROJ/" scripts/pages-functions/wrangler.toml > deploy/wrangler.toml
    echo "  ✓ deploy/wrangler.toml 준비 완료 (프로젝트: $PROJ)"
  else
    cp scripts/pages-functions/wrangler.toml deploy/wrangler.toml
    echo "  ✓ deploy/wrangler.toml 기본 템플릿 복사 완료 (배포 전 프로젝트 이름 확인)"
  fi
fi

echo ""
echo "=== [4/4] 동작 점검 ==="
if [ -f data/DATA.E5 ]; then
  SMOKE_DIR=$(mktemp -d)
  ./target/release/ekd5 shots data "$SMOKE_DIR" 60 60 >/dev/null
  rm -rf "$SMOKE_DIR"
  echo "  ✓ 엔진 헤드리스 구동 및 데이터 읽기 정상 확인!"
else
  echo "  ! data/ 가 아직 없어 엔진 구동 점검은 건너뛰었습니다."
fi

echo ""
echo "준비 완료! 다음 명령으로 바로 이어서 작업할 수 있습니다:"
echo "  - 로컬 브라우저 실행: ./scripts/dev.sh"
echo "  - Cloudflare 배포:   ./scripts/deploy.sh"
echo "  - AI 작업 이어하기:  이 폴더에서 claude 또는 agy 실행 (CLAUDE.md · AGENTS.md 자동 인식)"
