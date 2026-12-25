#!/usr/bin/env python3
"""bufflo-release — 빌드된 프로그램을 GitHub/Releases에 게시하고 buffsw 대기함으로 보낸다.

BuffloStudio v17이 호출한다 (BuffloBuild v41 게시 기능 이식). 프로그램마다 순서대로:
  1. 빌드 결과물(AppImage/APK) 찾기 (소스 폴더 + 공유 cargo target)
  2. 스크린샷 준비 (파일/폴더 선택 또는 화면 캡처) → docs/screenshot.*
     아이콘(src-tauri/icons) → docs/icon.png
  3. GitHub 조직 저장소 생성/소스 푸시 (비밀 파일이 스테이징되면 중단)
  4. GitHub Releases 생성/갱신 + AppImage/APK 첨부 → 다운로드 링크 확정
  5. 소개문·스크린샷·다운로드 링크를 BuffloSWAdmin 대기함에 넣기 (승인 후 게시)
하나가 실패해도 다음 프로그램은 계속 진행하고, 단계별 로그를 남긴다.
buffsw는 직접 게시하지 않는다. 대기함에 넣고 관리자 승인을 받는다. v38: Docker도 GitHub 소스+대기함으로 게시되고, 대기함 파일은 원자적으로 쓴다.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.parse
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bufflo_publish import (  # noqa: E402
    SECRET_PATTERNS, find_registration_json, integrate_remote_history,
    large_staged_files, load_json, prepare_git_repo, readme_oneline,
    classify_publish_failure, github_repo_description, repo_name, save_json,
    sw_register, unstage_build_outputs,
)

HOME = Path.home()


def log(pid, msg):
    print(f"@@{pid}@@ {msg}", flush=True)


def publish_event(pid, state, version="", detail="", github_url="",
                  release_url="", inbox_path="", github_reason="",
                  release_reason=""):
    """v36: structured per-program publish state for the list badge.
    The UI persists the final event in the registry, so success does
    not disappear when BuffloStudio restarts."""
    print("@@PUBLISH@@ " + json.dumps({
        "id": pid, "state": state, "version": version,
        "detail": detail, "github_url": github_url,
        "release_url": release_url, "inbox_path": inbox_path,
        "github_reason": github_reason, "release_reason": release_reason,
        "at": int(time.time()),
    }, ensure_ascii=False), flush=True)


def run(cmd, cwd=None):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)


def slugify(name, prog):
    slug = (prog.get("slug") or "").strip()
    if slug:
        return slug
    pid = prog.get("id", "")
    kind = prog.get("kind", "")
    if kind and pid.endswith("-" + kind):
        return pid[: -(len(kind) + 1)]
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-") or "bufflo-app"


def cargo_target_dirs(source):
    dirs = []
    if os.environ.get("CARGO_TARGET_DIR"):
        dirs.append(Path(os.environ["CARGO_TARGET_DIR"]).expanduser())
    for cfg in (HOME / ".cargo/config.toml", HOME / ".cargo/config"):
        try:
            m = re.search(r'target-dir\s*=\s*"([^"]+)"', cfg.read_text(encoding="utf-8"))
            if m:
                dirs.append(Path(m.group(1)).expanduser())
        except Exception:
            pass
    # v51: 실제 cargo target(z) 우선. 휴지통/lost+found는 아래에서 제외.
    dirs += [Path("/mnt/data/user/.cache/cargo-target"),
             HOME / ".cache/cargo-target", HOME / ".cargo-target",
             source / "src-tauri/target", source / "target"]
    seen, out = set(), []
    for d in dirs:
        if str(d) not in seen:
            seen.add(str(d))
            out.append(d)
    return out


def find_artifact(prog, source, artifact_kind="appimage"):
    kind = prog.get("kind", "linux")
    ext = ".deb" if artifact_kind == "ubuntu" else {"linux": ".appimage", "android": ".apk"}.get(kind)
    if not ext:
        return None
    name_key = re.sub(r"[^a-z0-9]", "", prog.get("name", "").lower())
    slug_key = re.sub(r"[^a-z0-9]", "", slugify(prog.get("name", ""), prog))
    roots = [source]
    if kind == "linux":
        for d in cargo_target_dirs(source):
            roots += [d / ("release/bundle/deb" if artifact_kind == "ubuntu" else "release/bundle/appimage"), d]
    else:
        roots += [source / "src-tauri/gen/android", HOME / ".cache/cargo-target"]
    matched, any_in_source = [], []
    for root in roots:
        if not root.is_dir():
            continue
        for p in root.rglob("*"):
            if not p.is_file() or p.suffix.lower() != ext:
                continue
            parts = set(p.parts)
            if "node_modules" in parts or ".git" in parts or "lost+found" in parts:
                continue
            if any(part.startswith(".Trash") for part in p.parts):
                continue
            key = re.sub(r"[^a-z0-9]", "", p.name.lower())
            try:
                mt = p.stat().st_mtime
            except OSError:
                continue
            if (name_key and name_key in key) or (slug_key and slug_key in key):
                matched.append((mt, p))
            elif str(p).startswith(str(source)):
                any_in_source.append((mt, p))
    pool = matched or any_in_source
    return max(pool)[1] if pool else None


def capture_screenshot(pid, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    tools = [
        ["spectacle", "-b", "-n", "-o", str(dest)],
        ["gnome-screenshot", "-f", str(dest)],
        ["scrot", str(dest)],
        ["maim", str(dest)],
        ["import", "-window", "root", str(dest)],
    ]
    log(pid, "스크린샷 캡처: 3초 뒤 화면을 찍습니다. 앱 창을 앞으로 두세요.")
    time.sleep(3)
    for cmd in tools:
        if shutil.which(cmd[0]):
            r = run(cmd)
            if r.returncode == 0 and dest.is_file() and dest.stat().st_size > 0:
                return dest
            log(pid, f"  캡처 도구 {cmd[0]} 실패: {(r.stderr or '')[:200]}")
    return None


def prepare_screenshot(pid, prog, source, opts, dry):
    """docs/screenshot.* 로 복사하고 파일명을 돌려준다 (없으면 None)."""
    slug = slugify(prog.get("name", ""), prog)
    chosen = None
    raw = (opts.get("screenshot") or "").strip()
    if raw:
        p = Path(raw).expanduser()
        if p.is_file():
            chosen = p
        elif p.is_dir():
            for cand in (f"{slug}.png", f"{slug}.jpg", f"{prog.get('name','')}.png",
                         "screenshot.png", "screenshot.jpg"):
                if (p / cand).is_file():
                    chosen = p / cand
                    break
            if not chosen:
                log(pid, f"  스크린샷 폴더에 {slug}.png 등이 없어요: {p}")
        else:
            log(pid, f"  스크린샷 경로가 없어요: {p}")
    if not chosen and opts.get("capture"):
        if dry:
            log(pid, "  [dry-run] 화면 캡처 예정 (spectacle/gnome-screenshot/scrot/maim)")
            return "screenshot.png"
        shot_dir = HOME / ".local/share/bufflobuild/screenshots"
        chosen = capture_screenshot(pid, shot_dir / f"{slug}-{date.today().isoformat()}.png")
        if not chosen:
            log(pid, "  ⚠ 캡처 도구가 없거나 실패했어요. 스크린샷 없이 계속합니다.")
    if not chosen:
        # 소스에 이미 넣어둔 스크린샷 재사용
        for cand in ("docs/screenshot.png", "docs/screenshot.jpg", "screenshot.png"):
            if (source / cand).is_file():
                return Path(cand).name if cand.startswith("docs/") else None
        return None
    ext = chosen.suffix.lower() if chosen.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp") else ".png"
    fname = "screenshot" + ext
    if dry:
        log(pid, f"  [dry-run] 스크린샷 {chosen} → docs/{fname}")
    else:
        (source / "docs").mkdir(parents=True, exist_ok=True)
        if chosen.resolve() != (source / "docs" / fname).resolve():
            shutil.copyfile(chosen, source / "docs" / fname)
        log(pid, f"  스크린샷: {chosen} → docs/{fname}")
    return fname


def prepare_icon(pid, source, dry):
    for cand in ("src-tauri/icons/256x256.png", "src-tauri/icons/128x128.png",
                 "icons/256x256.png", "docs/icon.png"):
        p = source / cand
        if p.is_file():
            if cand != "docs/icon.png" and not dry:
                (source / "docs").mkdir(parents=True, exist_ok=True)
                shutil.copyfile(p, source / "docs/icon.png")
            log(pid, f"  아이콘: {cand} → docs/icon.png")
            return "icon.png"
    return None


def build_manifest(prog, source, org):
    old = load_json(source / "bufflo.json", {})
    if not isinstance(old, dict):
        old = {}
    slug = slugify(prog.get("name", ""), prog)
    reg = find_registration_json(source / "_.zip", slug)
    name = prog.get("name") or old.get("name") or reg.get("name") or slug
    kind = prog.get("kind") or old.get("kind") or "linux"
    display = old.get("display_version") or reg.get("display_version", "")
    conf = load_json(source / "src-tauri/tauri.conf.json", {})
    if isinstance(conf, dict) and conf.get("version"):
        display = str(conf["version"])
        name = conf.get("productName") or name
    version = prog.get("version") or old.get("version") or reg.get("version") \
        or (f"v{display}" if display else "v1")
    readme = ""
    if (source / "README.md").is_file():
        readme = (source / "README.md").read_text(encoding="utf-8", errors="replace")
    summary = old.get("summary") or reg.get("summary") or prog.get("notes") \
        or readme_oneline(readme) or name
    repo = repo_name(name, slug)
    m = {
        "slug": slug, "name": name, "repo_name": repo, "kind": kind, "version": version,
        "display_version": display, "released_at": date.today().isoformat(),
        "summary": summary,
        "category": old.get("category") or reg.get("category", "데스크톱·유틸리티"),
        "title_ko": old.get("title_ko") or reg.get("title_ko") or name,
        "title_en": old.get("title_en") or reg.get("title_en") or name,
        "oneline_ko": old.get("oneline_ko") or reg.get("oneline_ko") or summary,
        "oneline_en": old.get("oneline_en") or reg.get("oneline_en") or summary,
        "intro_ko": old.get("intro_ko") or reg.get("intro_ko") or summary,
        "intro_en": old.get("intro_en") or reg.get("intro_en") or summary,
        "install_command": old.get("install_command") or reg.get("install_command", ""),
        "install_ko": old.get("install_ko") or reg.get("install_ko", ""),
        "install_en": old.get("install_en") or reg.get("install_en", ""),
        "file_name": old.get("file_name", ""),
        "github_url": f"https://github.com/{org}/{repo}",
        "download_url": old.get("download_url") or reg.get("download_url", ""),
        "icon_url": old.get("icon_url") or reg.get("icon_url", ""),
        "screenshot_url": old.get("screenshot_url") or reg.get("screenshot_url", ""),
    }
    if kind == "docker":
        # Docker는 AppImage/APK가 없다. GitHub 소스가 곧 배포물이고,
        # 대기함/관리자에는 compose 실행법과 소스 zip 링크를 넣는다.
        if m["category"] in ("", "Bufflo 프로그램"):
            m["category"] = "데스크톱·유틸리티"
        run_cmd = "./run.sh" if (source / "run.sh").is_file() else "docker compose up -d --build"
        # 이전 게시가 공백 든 저장소 이름으로 만든 설치 명령은 버리고 다시 만든다.
        if not m["install_command"] or (repo != name and name in m["install_command"]):
            m["install_command"] = f"git clone {m['github_url']}.git && cd {repo} && {run_cmd}"
        if not m["install_ko"]:
            m["install_ko"] = "GitHub에서 소스를 받아 폴더에서 실행하세요. 기존 data/와 .env는 지우지 마세요."
        if not m["install_en"]:
            m["install_en"] = "Clone the GitHub source and run it in the folder. Keep existing data/ and .env."
        m["file_name"] = f"{repo}-main.zip"
    return m


def github_push(pid, m, source, org, dry):
    repo = f"{org}/{m.get('repo_name') or repo_name(m['name'], m.get('slug', ''))}"
    if dry:
        log(pid, f"  [dry-run] GitHub {repo} 생성·소스 푸시 예정")
        return True, ""
    if not shutil.which("gh"):
        reason = classify_publish_failure("GitHub", "gh 없음")
        log(pid, f"  ✗ {reason} (sudo apt install gh)")
        return False, reason
    auth = run(["gh", "auth", "status"])
    if auth.returncode != 0:
        reason = classify_publish_failure("GitHub", "gh 로그인 필요 " + (auth.stderr or auth.stdout or ""))
        log(pid, f"  ✗ {reason}")
        return False, reason
    if run(["gh", "repo", "view", repo]).returncode != 0:
        r = run(["gh", "repo", "create", repo, "--public",
                 "--description",
                 github_repo_description(m["oneline_en"] or m["summary"])])
        if r.returncode != 0:
            reason = classify_publish_failure("저장소 생성", r.stderr or r.stdout)
            log(pid, f"  ✗ {reason}")
            return False, reason
        log(pid, f"  GitHub 저장소 생성: {repo}")
    note = prepare_git_repo(source, repo)
    if note:
        log(pid, f"  {note}")
    run(["git", "add", "-A"], cwd=source)
    # v40: .gitignore does not unstage files a previous aborted publish
    # already staged. Remove build outputs from the index explicitly;
    # they stay on disk and still go up as the Releases attachment.
    removed = unstage_build_outputs(source)
    if removed:
        log(pid, f"  빌드 산출물 {len(removed)}개를 소스에서 제외했어요 (Releases 첨부로만 올라갑니다): "
                 + ", ".join(removed[:3]))
    large = large_staged_files(source)
    if large:
        log(pid, "  ✗ GitHub 100MB 제한을 넘는 파일이 있어 푸시를 중단했어요: "
                 + ", ".join(f"{n} ({mb:.0f}MB)" for n, mb in large[:3]))
        log(pid, "    빌드 산출물이 아닌 큰 파일이에요. .gitignore에 넣거나 파일을 줄이고 다시 게시하세요.")
        return False
    staged = run(["git", "diff", "--cached", "--name-only"], cwd=source).stdout.splitlines()
    in_index = set(run(["git", "ls-files"], cwd=source).stdout.splitlines())
    secrets = [s for s in staged if s in in_index
               if any(Path(s).name == p or Path(s).name.endswith(p) for p in SECRET_PATTERNS)
               and not s.endswith(".example")]
    if secrets:
        reason = classify_publish_failure("GitHub push", "비밀 파일 " + ", ".join(secrets[:5]))
        log(pid, f"  ✗ {reason}")
        log(pid, "    .gitignore에 넣고 다시 게시하세요. (스테이징은 그대로 둡니다)")
        return False, reason
    if staged:
        r = run(["git", "commit", "-m", f"{m['name']} {m['version']}"], cwd=source)
        if r.returncode != 0:
            reason = classify_publish_failure("GitHub commit", r.stderr or r.stdout)
            log(pid, f"  ✗ {reason}")
            return False, reason
    # v28: existing repo history + freshly unpacked local source are
    # unrelated, so a plain push is rejected. Fetch and merge the remote
    # history first (tree stays exactly the current source), then push.
    ok_hist, note = integrate_remote_history(source, "main")
    if note:
        log(pid, f"  {note}")
    if not ok_hist:
        reason = classify_publish_failure("GitHub 히스토리", note)
        log(pid, f"  ✗ {reason}")
        return False, reason
    r = run(["git", "push", "-u", "origin", "HEAD:main"], cwd=source)
    if r.returncode != 0:
        reason = classify_publish_failure("GitHub push", r.stderr or r.stdout)
        log(pid, f"  ✗ {reason}")
        log(pid, f"    원본 오류 끝부분: {(r.stderr or '')[-600:]}")
        return False, reason
    log(pid, f"  GitHub 소스 푸시 완료: https://github.com/{repo}")
    return True, ""


def github_release(pid, m, org, artifact, dry):
    """릴리스 생성/갱신. 성공하면 다운로드 URL, 실패하면 None."""
    repo = f"{org}/{m.get('repo_name') or repo_name(m['name'], m.get('slug', ''))}"
    tag = f"v{m['display_version']}" if m["display_version"] else m["version"]
    if not tag.startswith("v"):
        tag = "v" + tag
    if m["kind"] in ("linux", "android") and not artifact:
        reason = classify_publish_failure("Releases", "빌드 결과물 없음")
        log(pid, f"  ✗ {reason}")
        return None, reason
    asset_url = ""
    if artifact:
        asset_url = (f"https://github.com/{repo}/releases/download/{tag}/"
                     + urllib.parse.quote(artifact.name))
    if dry:
        log(pid, f"  [dry-run] Releases {tag} 생성/갱신"
                 + (f" + 첨부 {artifact.name}" if artifact else " (첨부 없음)")
                 + (f" → {asset_url}" if asset_url else ""))
        return asset_url or f"https://github.com/{repo}/releases/tag/{tag}", ""
    if not shutil.which("gh"):
        reason = classify_publish_failure("Releases", "gh 없음")
        log(pid, f"  ✗ {reason}")
        return None, reason
    auth = run(["gh", "auth", "status"])
    if auth.returncode != 0:
        reason = classify_publish_failure("Releases", "gh 로그인 필요 " + (auth.stderr or auth.stdout or ""))
        log(pid, f"  ✗ {reason}")
        return None, reason
    notes = m["summary"] or m["name"]
    if m["kind"] == "docker":
        notes += "\n\nDocker: 첨부 파일 없이 GitHub 소스로 실행합니다."
        if m["install_command"]:
            notes += f"\n\n```bash\n{m['install_command']}\n```"
    if m["install_ko"]:
        notes += f"\n\n설치: {m['install_ko']}"
    exists = run(["gh", "release", "view", tag, "--repo", repo]).returncode == 0
    if exists:
        if artifact:
            r = run(["gh", "release", "upload", tag, str(artifact),
                     "--repo", repo, "--clobber"])
            if r.returncode != 0:
                reason = classify_publish_failure("Releases 첨부", r.stderr or r.stdout)
                log(pid, f"  ✗ {reason}")
                return None, reason
            log(pid, f"  Releases {tag} 첨부 갱신: {artifact.name}")
        else:
            log(pid, f"  Releases {tag} 이미 있음")
    else:
        cmd = ["gh", "release", "create", tag, "--repo", repo,
               "--title", f"{m['name']} {tag}", "--notes", notes]
        if artifact:
            cmd.append(str(artifact))
        r = run(cmd)
        if r.returncode != 0:
            reason = classify_publish_failure("Releases 생성", r.stderr or r.stdout)
            log(pid, f"  ✗ {reason}")
            return None, reason
        log(pid, f"  Releases {tag} 생성" + (f" + 첨부 {artifact.name}" if artifact else ""))
    return asset_url or f"https://github.com/{repo}/releases/tag/{tag}", ""


def publish_one(prog, opts):
    pid = prog.get("id") or slugify(prog.get("name", ""), prog)
    org = (opts.get("org") or "bufflo-apps").strip() or "bufflo-apps"
    dry = bool(opts.get("dry_run"))
    source = Path(prog.get("source", "")).expanduser()
    log(pid, f"== 게시 시작: {prog.get('name')} [{prog.get('kind')}] {source}")
    publish_event(pid, "publishing", prog.get("version", ""), "게시 시작")
    if not source.is_dir():
        log(pid, "  ✗ 소스 폴더가 없어요")
        publish_event(pid, "failed", prog.get("version", ""), "소스 폴더 없음")
        print(f"@@STATUS@@ {pid} failed", flush=True)
        return False
    m = build_manifest(prog, source, org)
    if m["repo_name"] != m["name"]:
        log(pid, f"  GitHub 저장소 이름: {m['name']} → {org}/{m['repo_name']} (공백·특수문자 정리)")
    # v29: Studio가 재사용하기로 정한 기존 결과물이 있으면 그 파일을
    # 정확히 쓴다 (다시 빌드하지 않고, 다른 폴더의 옛 파일을 집지 않음).
    exact = (opts.get("artifacts") or {}).get(pid, "")
    artifact = Path(exact).expanduser() if exact and Path(exact).expanduser().is_file() else find_artifact(prog, source, opts.get("artifact_kind", "appimage"))
    if artifact:
        log(pid, f"  빌드 결과물: {artifact} ({artifact.stat().st_size / 1048576:.1f}MB)")
    elif m["kind"] in ("linux", "android"):
        log(pid, "  ⚠ 빌드 결과물이 없어요 (빌드 먼저). 소스/소개 게시만 시도합니다.")
    shot = prepare_screenshot(pid, prog, source, opts, dry)
    icon = prepare_icon(pid, source, dry)
    raw = f"https://raw.githubusercontent.com/{org}/{m['repo_name']}/main/docs"
    if shot:
        m["screenshot_url"] = f"{raw}/{shot}"
    if icon:
        m["icon_url"] = f"{raw}/{icon}"
    # 다운로드 링크는 릴리스 성공 후 확정. bufflo.json에 먼저 적어 같이 푸시한다.
    tag = f"v{m['display_version']}" if m["display_version"] else m["version"]
    if artifact:
        m["download_url"] = (f"https://github.com/{org}/{m['repo_name']}/releases/download/"
                             f"{tag if tag.startswith('v') else 'v' + tag}/"
                             + urllib.parse.quote(artifact.name))
    if not dry:
        save_json(source / "bufflo.json", m)

    ok = True
    pushed = False
    github_reason = ""
    release_reason = ""
    stages = []
    if opts.get("do_github", True):
        pushed, github_reason = github_push(pid, m, source, org, dry)
        ok = ok and pushed
        stages.append("GitHub 완료" if pushed else f"GitHub 실패: {github_reason}")
        publish_event(pid, "publishing", m["version"], " · ".join(stages),
                      github_url=m["github_url"] if pushed else "",
                      github_reason=github_reason)
    else:
        log(pid, "  GitHub 소스 푸시 건너뜀 (옵션 꺼짐)")
        stages.append("GitHub 건너뜀")
    if opts.get("do_release", True):
        if opts.get("do_github", True) and not pushed and not dry:
            release_reason = "소스 푸시가 안 돼서 건너뜀"
            log(pid, f"  ✗ Releases 실패: {release_reason}")
            ok = False
            m["download_url"] = ""
            stages.append(f"Releases 실패: {release_reason}")
        else:
            url, release_reason = github_release(pid, m, org, artifact, dry)
            if url:
                # Docker 다운로드 링크는 릴리스 페이지가 아니라 소스 zip으로 확정한다.
                m["download_url"] = (f"https://github.com/{org}/{m['repo_name']}/archive/refs/heads/main.zip"
                                      if m["kind"] == "docker" else url)
                stages.append("Docker 소스 완료" if m["kind"] == "docker" else "Releases 완료")
            else:
                ok = False
                m["download_url"] = ""  # 죽은 링크를 buffsw에 올리지 않는다
                stages.append(f"Releases 실패: {release_reason}")
        publish_event(pid, "publishing", m["version"], " · ".join(stages),
                      github_url=m["github_url"] if pushed else "",
                      release_url=m["download_url"],
                      github_reason=github_reason,
                      release_reason=release_reason)
    else:
        log(pid, "  Releases 건너뜀 (옵션 꺼짐)")
        if m["kind"] == "docker" and pushed:
            m["download_url"] = f"https://github.com/{org}/{m['repo_name']}/archive/refs/heads/main.zip"
            stages.append("Docker 소스 완료")
        else:
            stages.append("Releases 건너뜀")
    if not dry:
        save_json(source / "bufflo.json", m)
    if opts.get("do_sw", True):
        if dry:
            log(pid, f"  [dry-run] buffsw 대기함 예정: {m['name']} {m['version']} "
                     f"다운로드={m['download_url'] or '(없음)'} "
                     f"스크린샷={m['screenshot_url'] or '(없음)'}")
            stages.append("대기함 예정")
            inbox_path = ""
        else:
            status, body = sw_register(m)
            log(pid, f"  buffsw 대기함: {body[:300]}")
            if status in (200, 201):
                stages.append("대기함 완료")
                # sw_register body starts with the inbox file path.
                inbox_path = body.split(" — ")[0].replace("대기함으로 보냈어요: ", "").strip()
            else:
                ok = False
                stages.append("대기함 실패")
                inbox_path = ""
    else:
        log(pid, "  buffsw 대기함 건너뜀 (옵션 꺼짐)")
        stages.append("대기함 건너뜀")
        inbox_path = ""
    log(pid, f"== {'게시 완료' if ok else '일부 실패'}: {m['name']} "
             f"GitHub={m['github_url']} 다운로드={m['download_url'] or '(없음)'}")
    inbox_done = any(x.startswith("대기함 완료") for x in stages)
    final_state = "success" if ok else ("partial" if pushed or m["download_url"] or inbox_done else "failed")
    publish_event(pid, final_state, m["version"], " · ".join(stages),
                  github_url=m["github_url"] if pushed else "",
                  release_url=m["download_url"],
                  inbox_path=locals().get("inbox_path", ""),
                  github_reason=github_reason,
                  release_reason=release_reason)
    print(f"@@STATUS@@ {pid} {'success' if ok else 'failed'}", flush=True)
    return ok


def main():
    if len(sys.argv) < 2:
        print("usage: bufflo_release.py <opts.json>", flush=True)
        return 2
    opts = load_json(Path(sys.argv[1]), {})
    programs = opts.get("programs", [])
    if not programs:
        print("게시할 프로그램이 없어요", flush=True)
        return 2
    failed = []
    for prog in programs:  # 하나 실패해도 다음은 계속
        try:
            if not publish_one(prog, opts):
                failed.append(prog.get("name", "?"))
        except Exception as e:  # noqa: BLE001
            pid = prog.get("id", "?")
            log(pid, f"  ✗ 예외: {e}")
            publish_event(pid, "failed", prog.get("version", ""), f"예외: {e}")
            print(f"@@STATUS@@ {pid} failed", flush=True)
            failed.append(prog.get("name", "?"))
    print(f"게시 완료: {len(programs) - len(failed)}/{len(programs)}개"
          + (f" (실패: {', '.join(failed)})" if failed else ""), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
