@AGENTS.md

# AI 작업 지침 (Claude Code / Antigravity 공통)

이 프로젝트를 새 컴퓨터나 새 세션에서 이어서 작업할 때 반드시 지켜야 할 핵심 원칙입니다.

## 1. 기본 원칙
- **항상 한국어로 응답**합니다.
- **기준은 무조건 "원작대로"(`EKD5.EXE`)**입니다. 임의로 수치를 추측하지 말고 `AGENTS.md`, 코드 내 `FUN_xxxxxxxx` 주석, `re/tools/` 스크립트, (필요 시 `./scripts/setup-re.sh` 로 생성한) `re/out/decompiled.c` 를 근거로 삼습니다.

## 2. 저작권 및 보안 규칙 (절대 준수)
- `data/`(원작 게임 데이터·음원·영상·아이콘), `re/out/`(Ghidra 디컴파일 덤프), `deploy/`(빌드 산출물), `LOCAL.md`·`.env.local`(접속 정보)은 `.gitignore` 처리되어 있으며 **절대 Git에 커밋하거나 공개하지 않습니다.**
- 배포 사이트 주소(`*.pages.dev`)와 비밀번호(`SITE_PASSWORD`)는 오직 로컬의 `LOCAL.md` 에만 보관하며, **커밋 메시지·코드·문서·대화창 응답 어디에도 절대 노출하지 않습니다.**
- 사이트 비밀번호 변경이나 저장소·배포 공개 여부 변경은 사용자의 명시적 요청 없이는 절대 수행하지 않습니다.

## 3. 새 환경 점검 및 주요 명령어
- **클론 직후 환경·자료 일괄 준비** (비공개 Git `recognitionor/ekd5-private` 에서 `re/out/`, `data/`, `deploy/` 무인 복원 + CLI·WASM 빌드까지 한 번에 수행; 영걸전 `../ekd1-remake` · 공명전 `../ekd2-remake` 까지 함께 받으려면 `--with-ports` 추가):
  ```sh
  ./scripts/setup.sh
  ./scripts/setup.sh --with-ports   # 선택: 영걸전(8081)·공명전(8082) 포팅판까지 동시 클론·복원
  ```
- **로컬 웹 서버 실행** (`http://localhost:8080`, 전장 전체 뷰어·테스트 `http://localhost:8080/test.html`):
  ```sh
  ./scripts/dev.sh
  ```
- **전체 캠페인 자동 진행 회귀 시험** (배포 전 필수 — 마지막에 `엔딩 0` 확인, 겹침·오류 0건 확인):
  ```sh
  EKD5_AUTOPLAY=1 EKD5_CHEAT=1 EKD5_OVERLAP=1 EKD5_AUTO=6 EKD5_PRESS="20:20" \
    ./target/release/ekd5 shots data /tmp/ekd5_reg 480000 500000
  ```
- **Cloudflare Pages 배포** (최초 1회 `npx wrangler login` 필요):
  ```sh
  ./scripts/deploy.sh
  ```
- **Git 커밋 작성자 고정**:
  ```sh
  git -c user.name=recognitionor -c user.email=32305874+recognitionor@users.noreply.github.com commit -m "커밋 메시지"
  ```
