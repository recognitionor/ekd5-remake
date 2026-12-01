#!/bin/sh
# 새 컴퓨터에서 git clone 직후 개발·실행·배포 환경을 한 번에 준비하는 스크립트.
#
# 사용법:
#   ./scripts/setup.sh                                   # 비공개 Git(ekd5-private)에서 re/out + data + 순정폴더(orig) 자동 복원
#   ./scripts/setup.sh --with-ports                      # 위 항목 + 형제 포팅판(../ekd1-remake 영걸전, ../ekd2-remake 공명전)까지 한꺼번에 클론·복원
#   ./scripts/setup.sh --with-cd                         # 위 항목 + 원작 CD 통 이미지(orig-cd/조조전.img 등)까지 복원
#   ./scripts/setup.sh --from-git                        # 비공개 Git(recognitionor/ekd5-private)에서 강제 복원
#   ./scripts/setup.sh --from-server                     # 배포된 비공개 Pages에서 data/ 자동 복원
#   ./scripts/setup.sh --from-disk "<설치 폴더>" [CD.ccd] # 원작 설치 폴더(+선택 CD)에서 직접 추출
#   ./scripts/setup.sh --skip-data                       # 도구·빌드·배포 설정만 먼저 준비
set -e
cd "$(dirname "$0")/.."

MODE="auto"
WITH_CD=0
WITH_PORTS=0
DISK_DIR=""
CD_FILE=""
PRIV_REPO="${EKD5_PRIVATE_REPO:-https://github.com/recognitionor/ekd5-private.git}"

while [ $# -gt 0 ]; do
  case "$1" in
    --with-cd)
      WITH_CD=1
      shift
      ;;
    --with-ports)
      WITH_PORTS=1
      shift
      ;;
    --from-git)
      MODE="git"
      shift
      ;;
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
      sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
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

if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
else
  export PATH="$HOME/.cargo/bin:$PATH"
fi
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
      if [ -f "$HOME/.cargo/env" ]; then
        . "$HOME/.cargo/env"
      else
        export PATH="$HOME/.cargo/bin:$PATH"
      fi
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
  set +e
  . "$HOME/.nvm/nvm.sh" >/dev/null 2>&1
  set -e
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
echo "=== [3/4] 역공학 산출물(re/out)·게임 자료(data/)·배포 설정(deploy/) 준비 ==="

pull_from_private_git() {
  TMP_PRIV=$(mktemp -d)
  echo "  → 비공개 저장소($PRIV_REPO)에서 re/out·data·순정폴더 가져오는 중..."
  CLONE_OK=0
  if command -v gh >/dev/null 2>&1; then
    if ! gh auth status >/dev/null 2>&1 && [ -t 0 ]; then
      echo "  ! GitHub CLI 로그인이 필요합니다. 브라우저 로그인 창을 엽니다..."
      gh auth login -p https -w || true
    fi
    if gh auth status >/dev/null 2>&1; then
      gh repo clone recognitionor/ekd5-private "$TMP_PRIV/repo" -- --depth 1 && CLONE_OK=1 || true
    fi
  fi
  if [ "$CLONE_OK" != "1" ]; then
    git clone --depth 1 "$PRIV_REPO" "$TMP_PRIV/repo" && CLONE_OK=1 || true
  fi
  if [ "$CLONE_OK" != "1" ]; then
    rm -rf "$TMP_PRIV"
    return 1
  fi
  if [ -d "$TMP_PRIV/repo/re/out" ]; then
    mkdir -p re/out
    cp -R "$TMP_PRIV/repo/re/out/." re/out/
    echo "  ✓ re/out/ 역공학 산출물 복원 완료"
  fi
  if [ -d "$TMP_PRIV/repo/data" ]; then
    mkdir -p data
    cp -R "$TMP_PRIV/repo/data/." data/
    echo "  ✓ data/ 원작 게임 자료 복원 완료"
  fi
  if [ -d "$TMP_PRIV/repo/orig" ]; then
    mkdir -p orig
    cp -R "$TMP_PRIV/repo/orig/." orig/
    echo "  ✓ orig/ 순정 설치 폴더(EKD5.EXE 등) 복원 완료"
  fi
  if [ -f "$TMP_PRIV/repo/deploy/wrangler.toml" ] && [ ! -f deploy/wrangler.toml ]; then
    mkdir -p deploy
    cp "$TMP_PRIV/repo/deploy/wrangler.toml" deploy/wrangler.toml
    echo "  ✓ deploy/wrangler.toml 복원 완료"
  fi
  rm -rf "$TMP_PRIV"
  return 0
}

pull_cd_from_private_git() {
  TMP_CD=$(mktemp -d)
  echo "  → 비공개 저장소(cd-backup 브랜치)에서 원작 CD 이미지 내려받는 중..."
  if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
    gh repo clone recognitionor/ekd5-private "$TMP_CD/cd" -- --depth 1 -b cd-backup
  else
    git clone --depth 1 -b cd-backup "$PRIV_REPO" "$TMP_CD/cd"
  fi
  mkdir -p orig-cd
  "$TMP_CD/cd/restore.sh" "$(pwd)/orig-cd"
  rm -rf "$TMP_CD"
}

if [ "$MODE" = "skip" ]; then
  echo "  → --skip-data 지정됨: 자료 복원을 건너뜁니다."
elif [ "$MODE" = "git" ]; then
  pull_from_private_git
elif [ "$MODE" = "server" ]; then
  python3 scripts/pull-data.py
elif [ "$MODE" = "disk" ]; then
  ./target/release/ekd5 extract "$DISK_DIR" data
  if [ -n "$CD_FILE" ]; then
    python3 -I scripts/extract-cd.py "$CD_FILE" data
  fi
else
  if [ -f data/DATA.E5 ] && [ -f re/out/decompiled.c ] && [ -f "orig/삼국지 조조전/EKD5.EXE" ]; then
    echo "  ✓ data/, re/out/, orig/ 가 이미 모두 준비되어 있습니다."
  elif pull_from_private_git; then
    :
  elif [ -f data/DATA.E5 ]; then
    echo "  ✓ 기존 data/ 폴더가 준비되어 있습니다. (re/out 은 비공개 Git 로그인 후 ./scripts/setup.sh --from-git 으로 받을 수 있습니다)"
  elif [ -n "${EKD5_SITE_URL:-}" ] || [ -f LOCAL.md ]; then
    python3 scripts/pull-data.py
  elif [ -t 0 ]; then
    echo "비공개 Git 자동 복원에 실패했습니다 (gh auth login 필요). 대체 방법을 선택해 주세요:"
    echo "  1) 기존에 배포해 둔 내 비공개 사이트(Cloudflare Pages)에서 내려받기"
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
    echo "  ! 비대화형 실행이며 자료가 없습니다. gh auth login 후 ./scripts/setup.sh 를 다시 실행하세요."
  fi
fi

if [ "$WITH_CD" = "1" ]; then
  pull_cd_from_private_git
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

if [ "$WITH_PORTS" = "1" ]; then
  echo ""
  echo "=== [추가] 형제 포팅판(../ekd1-remake 영걸전 · ../ekd2-remake 공명전) 준비 ==="
  PARENT_DIR="$(cd .. && pwd)"
  for PORT_REPO in ekd1-remake ekd2-remake; do
    TARGET_DIR="$PARENT_DIR/$PORT_REPO"
    if [ -d "$TARGET_DIR/.git" ]; then
      echo "  → $PORT_REPO 최신 코드 갱신 중..."
      git -C "$TARGET_DIR" pull --ff-only || true
    else
      echo "  → 비공개 저장소(recognitionor/$PORT_REPO) 클론 중..."
      if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
        gh repo clone "recognitionor/$PORT_REPO" "$TARGET_DIR"
      else
        git clone "https://github.com/recognitionor/$PORT_REPO.git" "$TARGET_DIR"
      fi
    fi
    (cd "$TARGET_DIR" && ./scripts/setup.sh)
  done
fi

echo ""
echo "준비 완료! 다음 명령으로 바로 이어서 작업할 수 있습니다:"
echo "  - 로컬 브라우저 실행: ./scripts/dev.sh (전장 뷰어: http://localhost:8080/test.html)"
echo "  - 영걸전·공명전 동시 복원: ./scripts/setup.sh --with-ports"
echo "  - Cloudflare 배포:   ./scripts/deploy.sh"
echo "  - AI 작업 이어하기:  이 폴더에서 claude 또는 agy 실행 (CLAUDE.md · AGENTS.md 자동 인식)"
