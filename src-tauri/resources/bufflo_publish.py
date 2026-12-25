#!/usr/bin/env python3
"""bufflo-publish — 소스 zip 한 번으로 등록·빌드목록·GitHub까지.

지금까지의 반복 작업:
  zip 풀기 → Versions/SW Web 등록 JSON 작성·등록 → BuffloBuild 목록 등록
  → programs.tsv 수정 → GitHub 저장소 생성·푸시·릴리스
를 한 줄로 줄인다.

사용법 (이게 전부):
  bufflo-publish bufflonotes-261219-v1.zip
  bufflo-publish *.zip                      # 여러 개 한 번에
  bufflo-publish --inbox ~/bufflo-inbox     # 폴더에 넣어둔 zip 전부

옵션:
  --dry-run        실제로 등록/푸시하지 않고 계획만 출력
  --no-sw          buffsw 대기함으로 보내지 않음
  --no-github      GitHub 건너뜀
  --no-build-list  BuffloBuild 목록 등록 건너뜀
  --build          등록 후 빌드까지 실행 (리눅스 AppImage/Android APK/Docker 확인)
  --release        GitHub 릴리스 생성 + AppImage/APK 있으면 첨부
  --force          같은 zip을 이미 처리했어도 다시 등록
  --org NAME       GitHub 조직 (기본 bufflo-apps, 환경변수 BUFFLO_ORG)
  --src-root DIR   소스 풀 위치 (기본 ~/devbox/src, 환경변수 BUFFLO_SRC_ROOT)

원리:
  1. zip 파일명(bufflonotes-261219-v1.zip)과 안의 tauri.conf.json /
     docker-compose.yml / build-android.sh를 읽어 이름·버전·종류
     (linux/docker/android)를 자동 판별한다.
  2. 소스를 SRC_ROOT/<slug>에 푼다 (zip-slip 방지, 비밀 파일 검사).
  3. 소스 안에 bufflo.json(단일 원본)을 만들거나 갱신한다.
     옆에 <slug>-swweb-등록자료.json이 있으면 소개문을 가져온다.
  4. 같은 bufflo.json에서 세 곳을 한 번에 등록한다:
     - BuffloSWAdmin 대기함 inbox JSON (관리자 승인 후 게시)
     - BuffloBuild ~/.local/share/bufflobuild/programs.json (빌드 목록)
     - GitHub 조직 저장소 생성·푸시 (+ --release면 릴리스)
     programs.tsv(github-register-all.sh용)도 같이 갱신한다.
  5. 처리한 zip의 sha256을 기록해, 같은 zip을 다시 넣으면 건너뛴다.

buffsw 게시는 직접 하지 않는다 (v35). 등록자료를 BuffloSWAdmin
대기함 폴더(~/.local/share/buffloswadmin/inbox/)에 JSON으로 넣고,
관리자가 대기함에서 승인해야 프로그램 목록에 들어간다. 토큰도
로그인도 필요 없다. 대기함 폴더는 BUFFLOSWADMIN_INBOX 환경변수로
바꿀 수 있다.
GitHub은 gh CLI 로그인(gh auth login)을 쓴다. 없으면 그 단계만
건너뛰고 이유를 알려준다 (나머지는 계속 진행).
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import zipfile
from datetime import date
from pathlib import Path

HOME = Path.home()
STATE_PATH = HOME / ".local/share/bufflo-publish/state.json"
BUILD_REGISTRY = HOME / ".local/share/bufflobuild/programs.json"

SECRET_PATTERNS = [".env", ".pem", ".key", "id_rsa", "push-alert.json",
                   "news-api.json", "credentials", ".sqlite", ".db"]
GITIGNORE_LINES = ["target/", "node_modules/", "dist/", "out/",
                   "**/target/", "**/node_modules/", "**/dist/", "**/out/",
                   "*.AppImage", "*.apk", "*.aab", ".env", ".env.*",
                   "!.env.example", "!.env.sample", "!.env.template", "*.pem",
                   "*.key", "*.sqlite", "*.db", "*.log", "push-alert.json",
                   "news-api.json", ".DS_Store"]


def log(msg):
    print(msg, flush=True)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def load_json(path, default):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except Exception:
        return default


def save_json(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
    tmp.replace(path)


def repo_name(name, slug=""):
    """GitHub 저장소 이름으로 쓸 수 있게 표시 이름을 정리한다 (v41).

    표시 이름은 그대로 두되 저장소 이름에는 공백·특수문자를 넣지 않는다.
    예: "Bufflositetester Docker" -> "Bufflositetester-Docker".
    이미 올바른 이름(BuffloTree, BuffloSiteTester)은 그대로 유지한다.
    GitHub은 공백 든 origin URL을 거부하므로(Malformed input) 게시 전에
    반드시 이 이름으로 저장소 생성·origin·다운로드 링크를 만든다.
    """
    raw = str(name or "").strip() or str(slug or "").strip()
    cleaned = re.sub(r"[^A-Za-z0-9._-]+", "-", raw)
    cleaned = re.sub(r"-{2,}", "-", cleaned).strip("-._")
    if not cleaned:
        cleaned = re.sub(r"[^A-Za-z0-9._-]+", "-", str(slug or "")).strip("-._")
    return cleaned or "bufflo-app"


GITHUB_REPO_DESCRIPTION_LIMIT = 350


def github_repo_description(text, limit=GITHUB_REPO_DESCRIPTION_LIMIT):
    """GitHub 저장소 설명만 350자 이하로 줄인다 (v47).

    GitHub createRepository는 설명이 350자를 넘으면 저장소 생성 자체를
    거부한다. 긴 소개문은 README와 buffsw 등록자료에 그대로 남기고,
    저장소 설명으로 넘기는 값만 여기서 줄인다. 줄일 때는 문장 경계를
    먼저 찾고, 쓸 만한 문장 경계가 없으면 단어 경계에서 자른다.
    """
    cleaned = " ".join(str(text or "").split())
    if len(cleaned) <= limit:
        return cleaned

    prefix = cleaned[:limit]
    sentence_ends = [
        match.end()
        for match in re.finditer(r"[.!?。！？]+[\"'”’)\]]*(?=\s|$)", prefix)
    ]
    # 너무 앞의 문장 경계에서 자르면 설명이 지나치게 짧아진다. 제한의
    # 60% 이상을 채우는 마지막 문장 경계가 있을 때만 그곳에서 끝낸다.
    usable_ends = [end for end in sentence_ends if end >= int(limit * 0.6)]
    if usable_ends:
        return prefix[:usable_ends[-1]].strip()

    word_end = prefix.rfind(" ")
    if word_end > 0:
        return prefix[:word_end].rstrip(" ,;:") + "…"
    return prefix[:limit - 1].rstrip() + "…"


# ---------- zip 분석 ----------

def parse_zip_name(name):
    """bufflonotes-261219-v1.zip -> (slug, version_label)"""
    stem = Path(name).stem
    m = re.match(r"(.+?)-(\d{6})-(v[\w.]+)$", stem)
    if m:
        return m.group(1), m.group(3)
    m = re.match(r"(.+?)-(v[\w.]+)$", stem)
    if m:
        return m.group(1), m.group(2)
    return stem, "v1"


def inspect_zip(zpath):
    """zip을 풀지 않고 이름·버전·종류·설명 후보를 읽는다."""
    slug, vlabel = parse_zip_name(zpath.name)
    info = {"slug": slug, "version": vlabel, "name": None,
            "display_version": "", "kind": "linux", "readme": "",
            "top": None, "files": []}
    with zipfile.ZipFile(zpath) as z:
        names = z.namelist()
        info["files"] = names
        tops = {n.split("/")[0] for n in names if n.strip("/")}
        if len(tops) == 1:
            info["top"] = tops.pop()
        rel = lambda n: n[len(info["top"]) + 1:] if info["top"] and n.startswith(info["top"] + "/") else n
        rels = {rel(n): n for n in names}
        if any(Path(r).name in ("docker-compose.yml", "docker-compose.yaml",
                                "compose.yml", "compose.yaml") for r in rels):
            info["kind"] = "docker"
        if "build-android.sh" in rels or slug.endswith("-android"):
            info["kind"] = "android"
        for cand in ("src-tauri/tauri.conf.json", "tauri.conf.json"):
            if cand in rels:
                try:
                    conf = json.loads(z.read(rels[cand]).decode("utf-8", "replace"))
                    info["name"] = conf.get("productName") or info["name"]
                    info["display_version"] = str(conf.get("version", ""))
                except Exception:
                    pass
        if "README.md" in rels:
            info["readme"] = z.read(rels["README.md"]).decode("utf-8", "replace")
        if "bufflo.json" in rels:
            try:
                info["manifest"] = json.loads(z.read(rels["bufflo.json"]).decode("utf-8", "replace"))
            except Exception:
                pass
    if not info["name"]:
        # bufflonotes -> BuffloNotes 식 추측은 하지 않는다. slug를 그대로
        # 쓰되, 등록자료 JSON이 있으면 그쪽 이름을 우선한다.
        info["name"] = slug
    return info


def find_registration_json(zpath, slug):
    """zip 옆이나 알려진 폴더에서 <slug>-swweb-등록자료.json 찾기."""
    cands = [zpath.parent / f"{slug}-swweb-등록자료.json",
             HOME / "workspace/proactivity/makeable-261219" / f"{slug}-swweb-등록자료.json",
             HOME / "workspace/your_files" / f"{slug}-swweb-등록자료.json"]
    for c in cands:
        if c.exists():
            d = load_json(c, {})
            return d.get("items", [d])[0] if isinstance(d, dict) else (d[0] if d else {})
    return {}


def readme_oneline(readme):
    for line in readme.splitlines():
        line = line.strip()
        if line and not line.startswith("#") and not line.startswith("-") \
                and not line.startswith("```"):
            return line[:200]
    return ""


def build_manifest(zpath, info, org):
    """bufflo.json 단일 원본을 만든다. 기존 manifest/등록자료가 우선."""
    reg = find_registration_json(zpath, info["slug"])
    old = info.get("manifest", {})
    name = old.get("name") or reg.get("name") or info["name"]
    kind = old.get("kind") or ("docker" if reg.get("is_docker") else
                                "android" if reg.get("is_android") else info["kind"])
    oneline_en = old.get("oneline_en") or reg.get("oneline_en") or readme_oneline(info["readme"])
    m = {
        "slug": info["slug"], "name": name, "kind": kind,
        "version": info["version"],
        "display_version": info["display_version"] or reg.get("display_version", ""),
        "released_at": date.today().isoformat(),
        "summary": old.get("summary") or reg.get("summary") or oneline_en,
        "category": old.get("category") or reg.get("category", "데스크톱·유틸리티"),
        "title_ko": old.get("title_ko") or reg.get("title_ko", ""),
        "title_en": old.get("title_en") or reg.get("title_en", ""),
        "oneline_ko": old.get("oneline_ko") or reg.get("oneline_ko", ""),
        "oneline_en": oneline_en,
        "intro_ko": old.get("intro_ko") or reg.get("intro_ko", ""),
        "intro_en": old.get("intro_en") or reg.get("intro_en", ""),
        "install_ko": old.get("install_ko") or reg.get("install_ko", ""),
        "install_en": old.get("install_en") or reg.get("install_en", ""),
        "file_name": zpath.name,
        "github_url": f"https://github.com/{org}/{repo_name(name, info['slug'])}",
        "download_url": old.get("download_url") or reg.get("download_url", ""),
        "icon_url": old.get("icon_url") or reg.get("icon_url", ""),
        "screenshot_url": old.get("screenshot_url") or reg.get("screenshot_url", ""),
    }
    return m


# ---------- 소스 풀기 ----------

def extract(zpath, dest, top):
    dest.mkdir(parents=True, exist_ok=True)
    secrets = []
    with zipfile.ZipFile(zpath) as z:
        for member in z.infolist():
            name = member.filename
            if top and name.startswith(top + "/"):
                name = name[len(top) + 1:]
            if not name or name.endswith("/"):
                continue
            target = (dest / name).resolve()
            if not str(target).startswith(str(dest.resolve())):
                raise ValueError(f"zip-slip 차단: {member.filename}")
            base = Path(name).name
            if any(base == p or base.endswith(p) for p in SECRET_PATTERNS):
                secrets.append(name)
                continue  # 비밀 파일은 풀지 않는다
            target.parent.mkdir(parents=True, exist_ok=True)
            with z.open(member) as src, open(target, "wb") as out:
                shutil.copyfileobj(src, out)
            if name.endswith(".sh"):
                target.chmod(0o755)
    return secrets


def ensure_gitignore(dest):
    gi = dest / ".gitignore"
    lines = gi.read_text(encoding="utf-8").splitlines() if gi.exists() else []
    for p in GITIGNORE_LINES:
        if p not in lines:
            lines.append(p)
    gi.write_text("\n".join(lines) + "\n", encoding="utf-8")



# v37: build outputs must never enter the source repo. Electron puts a
# >100MB AppImage plus linux-unpacked under dist/; GitHub rejects pushes
# containing files over 100MB (GH001), which is what broke BuffloBrowser.
BUILD_OUTPUT_DIRS = ("dist", "node_modules", "target", "out")
BUILD_OUTPUT_EXTS = (".appimage", ".apk", ".aab")


def _is_build_output(path):
    parts = path.split("/")
    return any(part in BUILD_OUTPUT_DIRS for part in parts[:-1]) or path.lower().endswith(BUILD_OUTPUT_EXTS)


def unstage_build_outputs(dest):
    """Remove build outputs from the git index (files stay on disk).

    v40: .gitignore alone is not enough. If a previous publish attempt
    already staged dist/*.AppImage and then aborted at the 100MB check,
    the index still holds them on retry (HEAD may even be unborn after
    the orphan-history reset), and `git add -A` keeps staged files even
    when they are now ignored. So explicitly unstage them every time.
    """
    tracked = run(["git", "ls-files"], cwd=dest).stdout.splitlines()
    bad = [t for t in tracked if _is_build_output(t)]
    for t in bad:
        run(["git", "rm", "-r", "--cached", "--ignore-unmatch", "--", t], cwd=dest)
    return bad


def prepare_git_repo(dest, repo):
    """gitignore/init/origin + keep build outputs out of the repo.

    Returns a note string when it had to clean something, else "".
    Files on disk are never deleted; only the git index/history is fixed.
    History is rebuilt (orphan) only when the remote is still empty, i.e.
    nothing was ever pushed successfully, so no published history is lost.
    """
    ensure_gitignore(dest)
    if not (dest / ".git").exists():
        run(["git", "init", "-b", "main"], cwd=dest)
    url = f"https://github.com/{repo}.git"
    cur = run(["git", "remote", "get-url", "origin"], cwd=dest)
    if cur.returncode != 0:
        run(["git", "remote", "add", "origin", url], cwd=dest)
    elif cur.stdout.strip() != url:
        run(["git", "remote", "set-url", "origin", url], cwd=dest)
    head = run(["git", "rev-parse", "--verify", "HEAD"], cwd=dest).returncode == 0
    if not head:
        # Retry after an aborted publish: index may still hold staged
        # build outputs even though there is no commit yet.
        bad = unstage_build_outputs(dest)
        if bad:
            return (f"이전 게시에서 스테이징된 빌드 산출물 {len(bad)}개를 "
                    f"인덱스에서 뺐어요 (파일은 지우지 않음): {', '.join(bad[:3])}")
        return ""
    names = run(["git", "log", "--all", "--name-only", "--pretty=format:"],
                cwd=dest).stdout.splitlines()
    bad = sorted({n for n in names if n and _is_build_output(n)})
    if not bad:
        return ""
    # Is the GitHub repo still empty? gh (already logged in for publish)
    # is more reliable than ls-remote, which can hang on credentials.
    remote_empty = False
    try:
        r = subprocess.run(["gh", "api", f"repos/{repo}/branches"],
                           capture_output=True, text=True, timeout=30)
        remote_empty = r.returncode == 0 and r.stdout.strip() in ("[]", "")
    except Exception:
        pass
    if not remote_empty:
        try:
            remote = subprocess.run(["git", "ls-remote", "origin"], cwd=dest,
                                    capture_output=True, text=True, timeout=15,
                                    env={**os.environ, "GIT_TERMINAL_PROMPT": "0"})
            remote_empty = remote.returncode == 0 and not remote.stdout.strip()
        except Exception:
            pass
    if remote_empty:
        # Nothing on GitHub yet: start history over without build outputs.
        run(["git", "branch", "-D", "bufflo-publish-clean"], cwd=dest)
        run(["git", "checkout", "--orphan", "bufflo-publish-clean"], cwd=dest)
        run(["git", "rm", "-r", "--cached", "."], cwd=dest)
        # branch -M main does NOT replace the existing main here; delete
        # the old ref and point HEAD at a fresh unborn main instead.
        run(["git", "update-ref", "-d", "refs/heads/main"], cwd=dest)
        run(["git", "symbolic-ref", "HEAD", "refs/heads/main"], cwd=dest)
        return (f"빌드 산출물 {len(bad)}개가 커밋에 섞여 있어 히스토리를 "
                f"새로 시작했어요 (파일은 지우지 않음): {', '.join(bad[:3])}")
    # Remote already has history: at least untrack build outputs now.
    unstage_build_outputs(dest)
    return f"빌드 산출물을 git 추적에서 뺐어요: {', '.join(bad[:3])}"


def large_staged_files(dest, limit_mb=95):
    """Staged files GitHub would reject (>100MB), checked before push."""
    out = []
    staged = run(["git", "ls-files"], cwd=dest).stdout.splitlines()  # index only; diff --cached also lists deletions
    for name in staged:
        f = dest / name
        try:
            size = f.stat().st_size
        except OSError:
            continue
        if size > limit_mb * 1048576:
            out.append((name, size / 1048576))
    return out

# ---------- 등록 3곳 ----------

PLATFORM_LABEL = {"linux": "Linux", "android": "Android", "docker": "Docker"}


def inbox_payload(m):
    """BuffloSWAdmin 대기함 JSON 한 건. 승인 전에는 공개되지 않는다."""
    version = m.get("display_version") or str(m.get("version", "")).lstrip("v")
    return [{
        "source": "bufflostudio",
        "kind": m.get("kind", "linux"),
        "name": m["name"],
        "slug": m["slug"],
        "category": m.get("category", ""),
        "platform": PLATFORM_LABEL.get(m.get("kind", "linux"), "Linux"),
        "homepage": m.get("github_url", ""),
        "github": m.get("github_url", ""),
        "oneline_ko": m.get("oneline_ko", ""),
        "oneline_en": m.get("oneline_en", ""),
        "intro_ko": m.get("intro_ko", ""),
        "intro_en": m.get("intro_en", ""),
        "install_command": m.get("install_command", ""),
        "install_guide": m.get("install_ko", "") or m.get("install_guide", ""),
        "install_en": m.get("install_en", ""),
        "version": version,
        "display_version": m.get("display_version", ""),
        "download_url": m.get("download_url", ""),
        "source_url": m.get("github_url", ""),
        "file_name": m.get("file_name", ""),
        "summary": m.get("summary", ""),
        "icon_url": m.get("icon_url", ""),
        "screenshot_url": m.get("screenshot_url", ""),
        "released_at": m.get("released_at", ""),
        "is_docker": m.get("kind") == "docker",
        "is_android": m.get("kind") == "android",
    }]


def inbox_dir():
    raw = os.environ.get("BUFFLOSWADMIN_INBOX", "").strip()
    if raw:
        return Path(raw).expanduser()
    return HOME / ".local/share/buffloswadmin/inbox"


def sw_register(m):
    """buffsw 직접 등록 대신 BuffloSWAdmin 대기함에 넣는다 (v35).

    같은 프로그램·버전을 다시 게시하면 같은 파일을 덮어써서 대기함에
    중복으로 쌓이지 않는다. 관리자가 열려 있으면 자동으로 대기함에 뜨고
    텔레그램 알람이 가며, 승인해야 게시된다.
    """
    folder = inbox_dir()
    try:
        folder.mkdir(parents=True, exist_ok=True)
        safe = re.sub(r"[^A-Za-z0-9._-]+", "-", f"{m['slug']}-{m['version']}")
        target = folder / f"bufflostudio-{safe}.json"
        # 관리자 자동 수신이 반쯤 쓴 JSON을 읽지 않게 임시 파일 후 교체한다.
        tmp = folder / f".bufflostudio-{safe}.tmp"
        save_json(tmp, inbox_payload(m))
        os.replace(tmp, target)
    except Exception as e:
        return 0, f"대기함에 넣지 못했어요: {e} (폴더: {folder})"
    return 200, (f"대기함으로 보냈어요: {target} — BuffloSWAdmin에서 "
                 "관리자 대기함에 자동으로 뜨고, 승인하면 게시됩니다. "
                 "승인 전에는 공개되지 않아요.")


BUILD_CMDS = {
    "linux": ("./build-appimage.sh", ""),
    "android": ("./build-android.sh build --apk", ""),
    "docker": ("docker compose config -q && docker compose build",
               "docker compose up -d"),
}


def register_build_list(m, dest):
    programs = load_json(BUILD_REGISTRY, [])
    if not isinstance(programs, list):
        programs = []
    pid = f"{m['slug']}-{m['kind']}"
    build_cmd, run_cmd = BUILD_CMDS[m["kind"]]
    entry = {"id": pid, "name": m["name"], "kind": m["kind"],
             "source": str(dest), "build_cmd": build_cmd,
             "run_cmd": run_cmd, "notes": m["summary"], "enabled": True}
    programs = [p for p in programs if p.get("id") != pid] + [entry]
    programs.sort(key=lambda p: (p.get("name", "").lower(), p.get("kind", "")))
    save_json(BUILD_REGISTRY, programs)
    return pid


def update_programs_tsv(m, tsv_path):
    rows = []
    if tsv_path.exists():
        rows = [l.rstrip("\n") for l in tsv_path.read_text(encoding="utf-8").splitlines()]
    header = "# repo\tdescription_en\tdescription_ko\tsource_dir_hint\tversion"
    if not rows or not rows[0].startswith("#"):
        rows.insert(0, header)
    ver = ("v" + m["display_version"]) if m["display_version"] else m["version"]
    new = "\t".join([repo_name(m["name"], m.get("slug", "")), m["oneline_en"] or m["summary"],
                     m["oneline_ko"] or m["summary"], m["slug"], ver])
    repo = repo_name(m["name"], m.get("slug", ""))
    rows = [r for r in rows if r.split("\t")[0] not in (m["name"], repo)] + [new]
    tsv_path.parent.mkdir(parents=True, exist_ok=True)
    tsv_path.write_text("\n".join(rows) + "\n", encoding="utf-8")


def classify_publish_failure(stage, text):
    """실제 stderr를 Bufflo가 바로 알 수 있는 한 줄 이유로 분류한다 (v43)."""
    t = str(text or "")
    low = t.lower()
    tail = " ".join(t.strip().splitlines()[-2:])[:240] if t.strip() else ""
    if "gh 없음" in t or "no such file" in low and "gh" in low:
        return "gh 명령이 없어요 (gh 설치 필요)"
    if "gh 로그인" in t or "not logged" in low or "authentication" in low or "bad credentials" in low or "401" in low:
        return "gh 로그인 필요 (gh auth login)"
    if "100mb" in low or "gh001" in low or "large files" in low:
        return "GitHub 100MB 제한을 넘는 파일이 있어요"
    if "비밀 파일" in t:
        return "비밀 파일이 스테이징돼 중단했어요 (.gitignore 확인)"
    if "already exists" in low or "name already exists" in low:
        return f"{stage} 이미 있어요: {tail}"
    if "permission" in low or "403" in low or "denied" in low or "not authorized" in low:
        return f"{stage} 권한 거부: {tail}"
    if "rejected" in low or "non-fast-forward" in low or "fetch first" in low:
        return f"{stage} push 거부 (원격 히스토리와 충돌): {tail}"
    if "could not resolve" in low or "connection" in low or "timed out" in low or "network" in low:
        return f"{stage} 네트워크 실패: {tail}"
    if "not found" in low or "404" in low:
        return f"{stage} 대상을 못 찾았어요 (저장소/조직 이름 확인): {tail}"
    if "빌드 결과물" in t or "artifact" in low:
        return "빌드 파일이 없어요 (먼저 빌드)"
    if "소스 폴더" in t:
        return "소스 폴더가 없어요 (먼저 빌드/zip 감지)"
    return f"{stage} 실패: {tail}" if tail else f"{stage} 실패 (이유 로그 없음)"


def run(cmd, cwd=None, check=False, env=None):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env)
    if check and r.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} 실패: {(r.stderr or r.stdout)[:400]}")
    return r


def integrate_remote_history(dest, branch="main"):
    """Fetch existing GitHub history and merge it before pushing (v28).

    A publish source folder is often freshly unpacked / git-init'ed, so its
    history is unrelated to the repo already on GitHub and a plain push is
    rejected ("remote contains work that you do not have locally"). Fetch
    the remote branch and record a merge commit whose tree is exactly the
    current local source (`-s ours`): published history is preserved, no
    old/deleted files come back, and the following push fast-forwards.
    Returns (ok, note). Empty remote / no such branch is fine.
    """
    if run(["git", "rev-parse", "--verify", "HEAD"], cwd=dest).returncode != 0:
        return True, ""
    env = {**os.environ, "GIT_TERMINAL_PROMPT": "0"}
    fetch = run(["git", "fetch", "origin", branch], cwd=dest, env=env)
    if fetch.returncode != 0:
        err = (fetch.stderr or fetch.stdout or "")
        low = err.lower()
        if "couldn't find remote ref" in low or "could not find remote ref" in low \
                or "remote branch" in low and "not found" in low:
            return True, f"원격 {branch} 브랜치가 아직 없어 새 히스토리로 푸시해요"
        return False, f"기존 GitHub 히스토리 가져오기 실패: {err[-800:]}"
    if run(["git", "rev-parse", "--verify", "FETCH_HEAD"], cwd=dest).returncode != 0:
        return True, ""
    # Already contains the remote tip: nothing to merge.
    if run(["git", "merge-base", "--is-ancestor", "FETCH_HEAD", "HEAD"],
           cwd=dest).returncode == 0:
        return True, ""
    # Merge commit needs an identity; set a local one only if missing.
    if run(["git", "config", "user.name"], cwd=dest).returncode != 0:
        run(["git", "config", "user.name", "Bufflo"], cwd=dest)
    if run(["git", "config", "user.email"], cwd=dest).returncode != 0:
        run(["git", "config", "user.email", "bufflo@localhost"], cwd=dest)
    merge = run(["git", "merge", "-s", "ours", "--allow-unrelated-histories",
                 "--no-edit", "-m",
                 f"Merge existing GitHub history ({branch})", "FETCH_HEAD"],
                cwd=dest, env=env)
    if merge.returncode != 0:
        # Leave no half-finished merge behind.
        run(["git", "merge", "--abort"], cwd=dest)
        return False, ("기존 GitHub 히스토리 합치기 실패: "
                       f"{(merge.stderr or merge.stdout or '')[-800:]}")
    return True, ("기존 GitHub 히스토리를 가져와 합쳤어요 "
                  "(현재 소스 내용 그대로 유지, 옛 파일은 되살리지 않음)")


def github_publish(m, dest, org, release, dry):
    if not shutil.which("gh"):
        return "실패: " + classify_publish_failure("GitHub", "gh 없음")
    if run(["gh", "auth", "status"]).returncode != 0:
        return "실패: " + classify_publish_failure("GitHub", "gh 로그인 필요")
    repo = f"{org}/{repo_name(m['name'], m.get('slug', ''))}"
    if dry:
        return f"[dry-run] {repo} 생성·푸시 예정"
    if run(["gh", "repo", "view", repo]).returncode != 0:
        r = run(["gh", "repo", "create", repo, "--public",
                 "--description",
                 github_repo_description(m["oneline_en"] or m["summary"])])
        if r.returncode != 0:
            return "실패: " + classify_publish_failure("저장소 생성", r.stderr or r.stdout)
    note = prepare_git_repo(dest, repo)
    if note:
        log(f"  {note}")
    run(["git", "add", "-A"], cwd=dest)
    removed = unstage_build_outputs(dest)
    if removed:
        log(f"  빌드 산출물 {len(removed)}개를 소스에서 제외했어요: {', '.join(removed[:3])}")
    large = [(n, mb) for n, mb in large_staged_files(dest) if not _is_build_output(n)]
    if large:
        return ("실패: GitHub 100MB 제한을 넘는 파일이 있어요: "
                + ", ".join(f"{n} ({mb:.0f}MB)" for n, mb in large[:3])
                + " — .gitignore에 넣고 다시 게시하세요")
    if run(["git", "diff", "--cached", "--quiet"], cwd=dest).returncode != 0:
        run(["git", "commit", "-m", f"{m['name']} {m['version']}"], cwd=dest)
    ok_hist, note = integrate_remote_history(dest, "main")
    if note:
        log(f"  {note}")
    if not ok_hist:
        return "실패: " + classify_publish_failure("GitHub 히스토리", note)
    r = run(["git", "push", "-u", "origin", "HEAD:main"], cwd=dest,
            env={**os.environ, "GIT_TERMINAL_PROMPT": "0"})
    if r.returncode != 0:
        return "실패: " + classify_publish_failure("GitHub push", r.stderr or r.stdout)
    msg = f"푸시 완료: https://github.com/{repo}"
    if release:
        tag = ("v" + m["display_version"]) if m["display_version"] else m["version"]
        assets = [str(p) for p in dest.rglob("*.AppImage")] + \
                 [str(p) for p in dest.rglob("*.apk")]
        assets = [a for a in assets if "/target/" not in a][:4]
        r = run(["gh", "release", "create", tag, "--repo", repo,
                 "--title", f"{m['name']} {tag}",
                 "--notes", m["summary"] or m["name"]] + assets)
        msg += f" / 릴리스 {tag}" + (f" (첨부 {len(assets)}개)" if assets else " (첨부 없음, 빌드 후 --release 재실행)")
        if r.returncode != 0 and "already exists" not in (r.stderr or ""):
            msg += f" 릴리스 실패: {(r.stderr or '')[:200]}"
    return msg


def do_build(m, dest):
    build_cmd, _ = BUILD_CMDS[m["kind"]]
    log(f"  빌드 실행: {build_cmd}  (in {dest})")
    r = subprocess.run(["bash", "-lc", build_cmd], cwd=dest)
    return "빌드 성공" if r.returncode == 0 else f"빌드 실패 (exit {r.returncode})"


# ---------- 메인 ----------

def process(zpath, args, state):
    digest = sha256(zpath)
    key = f"{zpath.name}:{digest[:16]}"
    if key in state and not args.force and not args.dry_run:
        log(f"== {zpath.name}: 이미 처리함 ({state[key]}), 건너뜀 (--force로 재등록)")
        return True
    info = inspect_zip(zpath)
    m = build_manifest(zpath, info, args.org)
    dest = Path(args.src_root).expanduser() / m["slug"]
    log(f"== {zpath.name} → {m['name']} {m['version']} [{m['kind']}]")
    log(f"   소스: {dest}")
    if args.dry_run:
        log(f"   [dry-run] buffsw 대기함: {json.dumps(inbox_payload(m)[0], ensure_ascii=False)[:300]}...")
        log(f"   [dry-run] BuffloBuild 목록 + programs.tsv + GitHub {args.org}/{repo_name(m['name'], m.get('slug', ''))}")
        return True
    secrets = extract(zpath, dest, info["top"])
    if secrets:
        log(f"   ⚠ 비밀 파일 {len(secrets)}개는 풀지 않았어요: {', '.join(secrets[:5])}")
    save_json(dest / "bufflo.json", m)
    ensure_gitignore(dest)
    ok = True
    if not args.no_sw:
        status, body = sw_register(m)
        log(f"   buffsw 대기함: {body[:300]}")
        ok = ok and status in (200, 201)
    if not args.no_build_list:
        pid = register_build_list(m, dest)
        log(f"   BuffloBuild 목록 등록: {pid} ({BUILD_REGISTRY})")
    tsv = Path(args.tsv).expanduser() if args.tsv else dest.parent / "programs.tsv"
    update_programs_tsv(m, tsv)
    log(f"   programs.tsv 갱신: {tsv}")
    if args.build:
        log("   " + do_build(m, dest))
    if not args.no_github:
        log("   GitHub: " + github_publish(m, dest, args.org, args.release, False))
    if ok:
        state[key] = f"{m['name']} {m['version']} {date.today().isoformat()}"
        save_json(STATE_PATH, state)
    return ok


def main():
    ap = argparse.ArgumentParser(description="소스 zip 한 번으로 등록·빌드목록·GitHub까지")
    ap.add_argument("zips", nargs="*", help="소스 zip 파일들")
    ap.add_argument("--inbox", help="zip이 든 폴더 (전부 처리)")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--no-sw", action="store_true", help="buffsw 대기함으로 보내지 않음")
    ap.add_argument("--no-github", action="store_true")
    ap.add_argument("--no-build-list", action="store_true")
    ap.add_argument("--build", action="store_true")
    ap.add_argument("--release", action="store_true")
    ap.add_argument("--force", action="store_true")
    ap.add_argument("--org", default=os.environ.get("BUFFLO_ORG", "bufflo-apps"))
    ap.add_argument("--src-root", default=os.environ.get(
        "BUFFLO_SRC_ROOT", "~/devbox/src"))
    ap.add_argument("--tsv", default="", help="programs.tsv 경로 (기본 SRC_ROOT/programs.tsv)")
    args = ap.parse_args()

    zips = [Path(z).expanduser() for z in args.zips]
    if args.inbox:
        zips += sorted(Path(args.inbox).expanduser().glob("*.zip"))
    if not zips:
        ap.print_help()
        return 2
    state = load_json(STATE_PATH, {})
    failed = 0
    for z in zips:
        if not z.exists():
            log(f"== {z}: 파일 없음")
            failed += 1
            continue
        try:
            if not process(z, args, state):
                failed += 1
        except Exception as e:
            log(f"== {z.name}: 실패 {e}")
            failed += 1
    log(f"완료: {len(zips) - failed}/{len(zips)}개 처리")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
