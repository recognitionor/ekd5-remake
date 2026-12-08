#!/bin/sh
# Cloudflare Pages 배포 (비밀번호 잠금 — 원본 데이터 포함이므로 공개 금지)
set -e
cd "$(dirname "$0")/.."
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
else
  export PATH="$HOME/.cargo/bin:$PATH"
fi
if [ -s "$HOME/.nvm/nvm.sh" ]; then
  set +e
  . "$HOME/.nvm/nvm.sh" >/dev/null 2>&1
  set -e
fi

# 다중 작업 환경 보호: 다른 환경에서 푸시한 최신 커밋을 누락한 채 구버전을 덮어써 배포하는 사고 방지
if [ -d .git ] && git fetch origin main >/dev/null 2>&1; then
  if ! git merge-base --is-ancestor origin/main HEAD 2>/dev/null; then
    if [ -z "$(git status --porcelain --untracked-files=no)" ]; then
      echo "원격(origin/main) 최신 커밋을 자동 반영합니다 (git pull --ff-only)..."
      git pull --ff-only origin main
    else
      echo "오류: 다른 작업 환경에서 푸시된 최신 커밋이 origin/main 에 있습니다. 먼저 로컬 변경 사항을 정리하고 git pull 을 실행해 주세요." >&2
      exit 1
    fi
  fi
fi

if [ ! -f data/DATA.E5 ]; then
  echo "오류: data/DATA.E5 가 없습니다. 먼저 ./scripts/setup.sh 로 게임 자료를 준비해 주세요." >&2
  exit 1
fi

# 잠금 미들웨어 항상 최신 상태로 보장 (비밀번호 잠금 없이 배포되는 사고 방지)
mkdir -p deploy/functions deploy/public
cp scripts/pages-functions/_middleware.js deploy/functions/_middleware.js

# deploy/wrangler.toml 자동 복원 (없으면 LOCAL.md 또는 환경변수에서 프로젝트 이름 추출)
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
    echo "deploy/wrangler.toml 생성 완료 (project: $PROJ)"
  else
    cp scripts/pages-functions/wrangler.toml deploy/wrangler.toml
  fi
fi

if grep -q 'name = "your-pages-project"' deploy/wrangler.toml; then
  echo "오류: deploy/wrangler.toml 의 name 값을 실제 Cloudflare Pages 프로젝트 이름으로 설정해 주세요." >&2
  exit 1
fi

./scripts/build-web.sh
rsync -a --delete --copy-links --exclude data web/ deploy/public/
rsync -a --delete data/ deploy/public/data/
LC_ALL=C ls -1 data | grep -v '^\.' > deploy/public/data/manifest.txt

VER=$(date +%s)
echo "$VER" > deploy/public/version.txt
# 켤 때 확인용: 같은 번호를 글루에 새김 (macOS/Linux 공통 python3 치환)
python3 - "$VER" <<'PY'
import pathlib, sys
ver = sys.argv[1]
p = pathlib.Path("deploy/public/ekd5.js")
s = p.read_text(encoding="utf-8")
old = 'const BUILD_VER = "dev";'
assert old in s, "BUILD_VER 치환 대상을 찾지 못했습니다"
p.write_text(s.replace(old, f'const BUILD_VER = "{ver}";', 1), encoding="utf-8")
ih = pathlib.Path("deploy/public/index.html")
ih.write_text(ih.read_text(encoding="utf-8").replace('src="ekd5.js"', f'src="ekd5.js?v={ver}"'), encoding="utf-8")
th = pathlib.Path("deploy/public/test.html")
if th.exists():
    th.write_text(th.read_text(encoding="utf-8").replace('const DATA_VER = "dev";', f'const DATA_VER = "{ver}";', 1), encoding="utf-8")
pathlib.Path("deploy/public/_headers").write_text("/\n  Cache-Control: no-cache\n/index.html\n  Cache-Control: no-cache\n/ekd5.js\n  Cache-Control: no-cache\n/test.html\n  Cache-Control: no-cache\n/battles.json\n  Cache-Control: no-cache\n", encoding="utf-8")
PY
grep -q "const BUILD_VER = \"$VER\";" deploy/public/ekd5.js

cd deploy
if command -v wrangler >/dev/null 2>&1; then
  wrangler pages deploy --branch main --commit-dirty=true
else
  npx --yes wrangler pages deploy --branch main --commit-dirty=true
fi
