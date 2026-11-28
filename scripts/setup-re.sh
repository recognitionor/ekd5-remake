#!/bin/sh
# (선택) 원작 EKD5.EXE 역공학 참고용 Ghidra 디컴파일 덤프(re/out/) 재생성 스크립트.
# 일반 플레이·빌드·배포에는 필요 없으며, 원작 함수(FUN_xxxxxxxx)를 새로 대조할 때만 사용합니다.
#
# 사용: GHIDRA_INSTALL_DIR=/path/to/ghidra ./scripts/setup-re.sh "<EKD5.EXE 경로>"
set -e
cd "$(dirname "$0")/.."

EXE_PATH="${1:-}"
if [ -z "$EXE_PATH" ] || [ ! -f "$EXE_PATH" ]; then
  echo "사용법: GHIDRA_INSTALL_DIR=/path/to/ghidra ./scripts/setup-re.sh \"<EKD5.EXE 경로>\"" >&2
  exit 1
fi

GHIDRA="${GHIDRA_INSTALL_DIR:-}"
if [ -z "$GHIDRA" ]; then
  for d in "$HOME"/tools/ghidra_* /Applications/ghidra_* /opt/ghidra*; do
    if [ -x "$d/support/analyzeHeadless" ]; then
      GHIDRA="$d"
      break
    fi
  done
fi

if [ -z "$GHIDRA" ] || [ ! -x "$GHIDRA/support/analyzeHeadless" ]; then
  echo "오류: Ghidra 의 analyzeHeadless 를 찾지 못했습니다. GHIDRA_INSTALL_DIR 환경변수를 지정해 주세요." >&2
  exit 1
fi

mkdir -p re/out
TMP_PROJ=$(mktemp -d)
trap 'rm -rf "$TMP_PROJ"' EXIT

echo "Ghidra 헤드리스 분석 및 re/out/ 덤프 생성 중... (수 분 소요)"
"$GHIDRA/support/analyzeHeadless" "$TMP_PROJ" ekd5 \
  -import "$EXE_PATH" \
  -scriptPath "$(pwd)/re/scripts" \
  -postScript DumpAll.java "$(pwd)/re/out" \
  -postScript VmHandlers.java "$(pwd)/re/out"

echo "완료: re/out/ (decompiled.c, strings.txt, imports.txt, vm_handlers.c, vm_table.txt)"
