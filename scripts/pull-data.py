#!/usr/bin/env python3
"""배포된 비공개 Cloudflare Pages 서버에서 data/ 자료를 한 번에 내려받는 도구.

새 컴퓨터에서 원작 CD/설치본을 따로 옮기지 않아도, 본인이 배포해 둔 비공개 사이트 주소와
비밀번호만으로 data/ 폴더(E5, EEX, WAV, ICONS.BIN, TXT, BGM m4a, 동영상 mp4, 아이콘 png)를
그대로 복원합니다. (사이트 주소와 비밀번호는 절대 저장소에 커밋하지 않으며 LOCAL.md 에만 보관)

사용:
  python3 scripts/pull-data.py
  EKD5_SITE_URL="https://..." EKD5_PASSWORD="..." python3 scripts/pull-data.py
"""
from __future__ import annotations

import argparse
import base64
import concurrent.futures
import getpass
import os
import pathlib
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
LOCAL_MD = REPO_ROOT / "LOCAL.md"

# manifest.txt 가 아직 없는 이전 배포본에서도 누락 없이 받기 위한 추가 후보 목록
OPTIONAL_EXTRAS = (
    [f"BGM{i:02d}.m4a" for i in range(1, 26)]
    + ["LOGO.mp4", "OPEN.mp4", "END.mp4"]
    + ["icon-180.png", "icon-192.png", "icon-512.png"]
    + [f"MCALL{i:02d}.E5" for i in range(0, 26)]
    + [f"HM{i:02d}.E5" for i in range(0, 60)]
)

REQUIRED_CORE = [
    "DATA.E5",
    "IMSG.E5",
    "S_00.EEX",
    "ICONS.BIN",
    "TUTOR.TXT",
    "JOBS.TXT",
    "TERRAIN.TXT",
]


def read_local_md() -> dict[str, str]:
    info: dict[str, str] = {}
    for candidate in (LOCAL_MD, REPO_ROOT / ".env.local"):
        if not candidate.is_file():
            continue
        text = candidate.read_text(encoding="utf-8", errors="ignore")
        for key in ("EKD5_SITE_URL", "EKD5_PASSWORD", "EKD5_PAGES_PROJECT"):
            m = re.search(rf"^{key}\s*=\s*['\"]?([^'\"\n\r]+)['\"]?", text, re.M)
            if m and key not in info:
                info[key] = m.group(1).strip()
        if "EKD5_SITE_URL" not in info:
            m = re.search(r"(https?://[^\s`'\"<>]+pages\.dev[^\s`'\"<>]*)", text)
            if m:
                u = urllib.parse.urlsplit(m.group(1))
                info["EKD5_SITE_URL"] = f"{u.scheme}://{u.netloc}"
        if "EKD5_PASSWORD" not in info:
            m = re.search(r"(?:비밀번호|SITE_PASSWORD|password)\s*[:=]\s*`?([^\s`]+)`?", text, re.I)
            if m:
                info["EKD5_PASSWORD"] = m.group(1).strip()
    return info


def save_local_md(site_url: str, password: str) -> None:
    u = urllib.parse.urlsplit(site_url)
    host = u.netloc.lower()
    proj = ""
    m = re.search(r"(?:^|\.)([a-z0-9-]+)\.pages\.dev$", host)
    if m:
        proj = m.group(1)
    lines = [
        "# 로컬 전용 설정 (절대 Git 커밋 금지 — .gitignore 등록됨)",
        f"EKD5_SITE_URL={site_url}",
        f"EKD5_PASSWORD={password}",
    ]
    if proj:
        lines.append(f"EKD5_PAGES_PROJECT={proj}")
    LOCAL_MD.write_text("\n".join(lines) + "\n", encoding="utf-8")
    try:
        os.chmod(LOCAL_MD, 0o600)
    except OSError:
        pass


def normalize_base_url(raw: str) -> str:
    raw = raw.strip()
    if not raw:
        return ""
    if not raw.startswith(("http://", "https://")):
        raw = "https://" + raw
    u = urllib.parse.urlsplit(raw)
    return f"{u.scheme}://{u.netloc}"


def is_html_fallback(content_type: str, body: bytes) -> bool:
    ct = (content_type or "").lower()
    if "text/html" in ct:
        return True
    head = body[:64].lstrip().lower()
    return head.startswith((b"<!doctype html", b"<html"))


def fetch_bytes(base_url: str, auth_header: str, rel_path: str, timeout: int = 30) -> bytes | None:
    quoted = "/".join(urllib.parse.quote(part) for part in rel_path.split("/"))
    url = f"{base_url}/{quoted}"
    req = urllib.request.Request(
        url,
        headers={
            "Authorization": auth_header,
            "Accept": "application/octet-stream,*/*;q=0.8",
            "User-Agent": "ekd5-remake-setup/1.0",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            body = resp.read()
            if is_html_fallback(resp.headers.get("Content-Type", ""), body):
                return None
            return body
    except urllib.error.HTTPError as e:
        if e.code in (401, 403):
            raise PermissionError(f"인증 실패 (HTTP {e.code}): 사이트 주소 또는 비밀번호를 확인해 주세요.") from e
        if e.code == 404:
            return None
        raise RuntimeError(f"{rel_path} 다운로드 실패 (HTTP {e.code})") from e


def main() -> int:
    ap = argparse.ArgumentParser(description="배포된 Cloudflare Pages에서 data/ 자료 복원")
    ap.add_argument("--url", default="", help="배포된 사이트 주소 (예: https://<프로젝트>.pages.dev)")
    ap.add_argument("--password", default="", help="사이트 잠금 비밀번호 (SITE_PASSWORD)")
    ap.add_argument("--out", default=str(REPO_ROOT / "data"), help="저장할 data 폴더 경로")
    ap.add_argument("--jobs", type=int, default=8, help="동시 다운로드 수 (기본 8)")
    ap.add_argument("--force", action="store_true", help="이미 있는 파일도 다시 받기")
    ap.add_argument("--no-save-local", action="store_true", help="입력한 주소·비밀번호를 LOCAL.md 에 저장하지 않음")
    args = ap.parse_args()

    stored = read_local_md()
    site_url = normalize_base_url(args.url or os.environ.get("EKD5_SITE_URL", "") or stored.get("EKD5_SITE_URL", ""))
    password = args.password or os.environ.get("EKD5_PASSWORD", "") or stored.get("EKD5_PASSWORD", "")

    prompted = False
    if not site_url:
        if not sys.stdin.isatty():
            print("오류: EKD5_SITE_URL 환경변수 또는 LOCAL.md 설정이 필요합니다.", file=sys.stderr)
            return 1
        site_url = normalize_base_url(input("배포된 사이트 주소 (예: https://xxx.pages.dev): "))
        prompted = True
    if not password:
        if not sys.stdin.isatty():
            print("오류: EKD5_PASSWORD 환경변수 또는 LOCAL.md 설정이 필요합니다.", file=sys.stderr)
            return 1
        password = getpass.getpass("사이트 비밀번호 (SITE_PASSWORD): ").strip()
        prompted = True

    if not site_url or not password:
        print("오류: 사이트 주소와 비밀번호를 모두 입력해야 합니다.", file=sys.stderr)
        return 1

    token = base64.b64encode(f"ekd5:{password}".encode("utf-8")).decode("ascii")
    auth_header = f"Basic {token}"

    out_dir = pathlib.Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    print(f"[1/3] 서버 연결 및 파일 목록 확인 중... ({site_url})")
    try:
        manifest_raw = fetch_bytes(site_url, auth_header, "data/manifest.txt")
        index_raw = fetch_bytes(site_url, auth_header, "data/index.txt")
    except Exception as e:
        print(f"오류: {e}", file=sys.stderr)
        return 1

    if index_raw is None and manifest_raw is None:
        print("오류: 서버에서 data/index.txt 를 찾지 못했습니다. 주소를 확인해 주세요.", file=sys.stderr)
        return 1

    if prompted and not args.no_save_local and not LOCAL_MD.exists():
        save_local_md(site_url, password)
        print("  → 입력한 접속 정보를 LOCAL.md (gitignore) 에 저장했습니다.")

    required_files: list[str] = []
    optional_files: list[str] = []
    seen: set[str] = set()

    if index_raw is not None:
        (out_dir / "index.txt").write_bytes(index_raw)
        seen.add("index.txt")
        for line in index_raw.decode("utf-8", errors="ignore").splitlines():
            name = line.strip()
            if name and name not in seen:
                seen.add(name)
                required_files.append(name)

    if manifest_raw is not None:
        (out_dir / "manifest.txt").write_bytes(manifest_raw)
        seen.add("manifest.txt")
        for line in manifest_raw.decode("utf-8", errors="ignore").splitlines():
            name = line.strip()
            if name and name not in seen:
                seen.add(name)
                required_files.append(name)
    else:
        for name in OPTIONAL_EXTRAS:
            if name not in seen:
                seen.add(name)
                optional_files.append(name)

    tasks: list[tuple[str, bool]] = [(f, True) for f in required_files] + [(f, False) for f in optional_files]
    downloaded = 0
    skipped = 0
    total_bytes = 0

    def worker(item: tuple[str, bool]) -> tuple[str, str, int]:
        name, is_req = item
        dst = out_dir / name
        if not args.force and dst.is_file() and dst.stat().st_size > 0:
            return (name, "skip", dst.stat().st_size)
        data = fetch_bytes(site_url, auth_header, f"data/{name}", timeout=60)
        if data is None:
            if is_req:
                raise RuntimeError(f"필수 파일 누락: data/{name}")
            return (name, "absent", 0)
        dst.parent.mkdir(parents=True, exist_ok=True)
        tmp = dst.with_suffix(dst.suffix + ".part")
        tmp.write_bytes(data)
        tmp.replace(dst)
        return (name, "ok", len(data))

    print(f"[2/3] 게임 자료 내려받는 중... (필수 {len(required_files)}개 + 추가 확인 {len(optional_files)}개)")
    errors: list[str] = []
    done_count = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.jobs)) as ex:
        futs = [ex.submit(worker, t) for t in tasks]
        for fut in concurrent.futures.as_completed(futs):
            done_count += 1
            try:
                name, status, sz = fut.result()
                if status == "ok":
                    downloaded += 1
                    total_bytes += sz
                elif status == "skip":
                    skipped += 1
                    total_bytes += sz
                if done_count % 50 == 0 or done_count == len(tasks):
                    print(f"  진행: {done_count}/{len(tasks)} (새로 받음 {downloaded}, 기존 유지 {skipped})")
            except Exception as e:
                errors.append(str(e))

    if errors:
        for err in errors[:10]:
            print(f"오류: {err}", file=sys.stderr)
        return 1

    # 로컬 manifest.txt 갱신
    all_local = sorted(p.name for p in out_dir.iterdir() if p.is_file() and not p.name.startswith("."))
    (out_dir / "manifest.txt").write_text("\n".join(all_local) + "\n", encoding="utf-8")

    missing_core = [f for f in REQUIRED_CORE if not (out_dir / f).is_file()]
    if missing_core:
        print(f"오류: 핵심 데이터 파일이 누락되었습니다: {', '.join(missing_core)}", file=sys.stderr)
        return 1

    mb = total_bytes / (1024 * 1024)
    print(f"[3/3] 완료: 총 {len(all_local)}개 파일 ({mb:.1f} MB) → {out_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
