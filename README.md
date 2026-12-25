# OMA Build Studio

**Rust build, source management, and backup — all in one place.**

OMA Build Studio manages many small Rust/Linux apps from a single
desktop program: it detects new app zips and versions, builds them
(fast Ubuntu `.deb`, AppImage for final releases), keeps source and
version history organized, prepares GitHub/Forgejo publishing, and
backs everything up (zip folders, source, and the Studio DB) to
Google Drive via `rclone`. No switching between terminals, file
managers, and backup scripts — build, source, and backup are one flow.

Built with Rust + Tauri. Linux first.

<!-- Screenshot: add docs/screenshot.png, then uncomment:
![OMA Build Studio](docs/screenshot.png)
-->

## Features

The core is three things in one flow:

1. **Rust build** — build/test each app, batch-build many apps,
   progress/status/completion always shown.
2. **Source management** — fixed app numbers, version detection from
   zips and `*-studio.json`, version history, old versions to backup,
   GitHub/Forgejo publish preparation.
3. **Backup** — one click backs up zip folders, source, and the
   Studio DB to Google Drive via `rclone` (copy only, preview first).

- App list with fixed app numbers; new versions are detected from zip files
  and each app's `*-studio.json`.
- Version history per app, with old versions moved to backup.
- Build/test per app (`.deb` fast build, AppImage for final release),
  with progress, status, and completion shown in the log panel.
- Batch build/publish preparation for distribution apps: completed stages
  are skipped, failures are recorded with a reason, and nothing runs
  automatically — every step starts from a button you press.
- Publish preparation for GitHub (source + Releases) using your existing
  `gh` login. Studio stores no token or password. GitHub upload is a
  Settings toggle, off by default; the feature stays, enable it in
  Settings to publish.
- Screenshot upload per app (multiple images).
- Self-registration: OMA Build Studio registers itself as app 112, so its own
  zip can be scanned, built, and prepared for publishing like any other app.
- Auto-recognition, Forgejo, GitHub upload, and Google Drive upload via
  `rclone` are Settings options. Forgejo, GitHub, and Google upload are
  off by default; turn
  them on and enter your own address/folder/remote in Settings.
  Google backup is copy only, preview first.

## Build

```bash
./build-appimage.sh --install-deps --install
```

Or build only:

```bash
./build-appimage.sh
```

## Settings

Folders and the GitHub organization are set in **Settings** inside
the app. Auto-recognition is a Settings toggle. Forgejo, GitHub, and
Google upload are off by default; enable them in Settings and enter your
own Forgejo address/shared folder and rclone remote/backup folder.
Existing saved settings are kept as-is.

## License

MIT — see [LICENSE](LICENSE). Copyright (c) 2026 Bufflo.
The name, logo, and icons are not covered by the MIT license.

---

# OMA Build Studio (한국어)

**Rust 빌드, 소스관리, 백업까지 한 번에 됩니다.**

작은 Rust/리눅스 앱 여러 개를 데스크탑 프로그램 하나로 관리해요.
새 앱 zip과 버전을 자동 인식하고, 빌드하고(빠른 Ubuntu `.deb`,
최종 배포는 AppImage), 소스와 버전 이력을 정리하고,
GitHub/Forgejo 게시를 준비하고, zip 폴더·소스·Studio DB를
`rclone`으로 구글 드라이브에 백업해요. 터미널, 파일관리자,
백업 스크립트를 오갈 필요 없이 빌드·소스·백업이 한 흐름이에요.

Rust + Tauri로 만들었고, 리눅스 먼저예요.

## 기능

핵심은 세 가지가 한 흐름으로 되는 거예요.

1. **Rust 빌드** — 앱별 빌드·테스트, 여러 앱 일괄 빌드,
   진행·상태·완료를 항상 표시
2. **소스관리** — 고정 앱 번호, zip과 `*-studio.json`으로 버전 인식,
   버전 이력, 옛 버전 backup 이동, GitHub/Forgejo 게시 준비
3. **백업** — 한 번 클릭으로 zip 폴더·소스·Studio DB를
   `rclone` 구글 드라이브 백업 (복사만, 미리보기 먼저)

- 고정 앱 번호로 앱 목록 관리, zip 파일과 앱별 `*-studio.json`으로
  새 버전 자동 인식
- 앱별 버전 이력, 옛 버전은 backup으로 이동
- 앱별 빌드·테스트, 진행·상태·완료를 알림창에 표시
- 배포용 앱 일괄 빌드·게시 준비: 완료 단계는 건너뛰고, 실패는 이유를
  기록해요. 자동 실행은 없고 전부 버튼을 눌러야 시작해요
- GitHub 게시 준비(소스 + Releases)는 기존 `gh` 로그인을 써요.
  토큰·비밀번호를 저장하지 않아요. GitHub 업로드는 설정 토글이라
  기본 꺼짐이고, 기능은 그대로 있어 설정에서 켜면 돼요
- 앱별 캡처 여러 장 업로드
- 자동인식, Forgejo, GitHub 업로드, `rclone` 구글 업로드는 설정에서
  켜고 값을 넣어요. Forgejo·GitHub·구글 업로드는 기본 꺼짐이에요. 구글 백업은 복사만 하고
  미리보기를 먼저 봐요

## 빌드

```bash
./build-appimage.sh --install-deps --install
```

## 설정

폴더와 GitHub 조직은 앱 안 **설정**에서 지정해요. 자동인식은
설정에서 켜고 끄고, Forgejo·GitHub·구글 업로드는 기본 꺼짐이라
설정에서 켠 뒤 자기 주소·폴더·remote를 넣으면 돼요. 이미 저장된 설정은 그대로 유지돼요.

## 라이선스

MIT — [LICENSE](LICENSE) 참고. Copyright (c) 2026 Bufflo.
이름·로고·아이콘은 MIT 라이선스에 포함되지 않아요.
