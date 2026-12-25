# TailSync

Tailscale에 연결된 기기끼리 폴더를 동기화하는 데스크톱 앱과 CLI입니다.

## 설치

```sh
curl -fsSL https://github.com/Fred-Ko/tailsync/releases/latest/download/install.sh | sh
```

macOS와 Linux에서 최신 앱과 CLI를 함께 설치합니다. GitHub 로그인과 관리자 권한은 필요하지 않습니다. 앱을 종료한 뒤 같은 명령을 다시 실행하면 업데이트할 수 있습니다.

- **macOS 14 이상**에서 Apple Silicon과 Intel을 지원합니다. 앱은 `~/Applications/TailSync.app`에 설치됩니다. 현재 Mac 빌드에는 자체 서명을 적용하며 Apple Developer ID 서명과 공증은 적용하지 않습니다.
- **Linux x86_64**에서는 시스템에 맞춰 RPM, DEB 또는 AppImage를 선택하고 사용자 앱 메뉴에 등록합니다. Linux ARM은 지원하지 않습니다. RPM과 DEB에는 GTK 3, WebKitGTK 4.1, GStreamer가 필요합니다.
- **Windows**에서는 [최신 릴리스](https://github.com/Fred-Ko/tailsync/releases/latest)에서 x64 또는 ARM64용 설치 파일을 받으세요.

CLI는 `~/.local/bin/tailsync`에 설치됩니다. `~/.local/bin/tailsync --version`으로 버전을 확인할 수 있습니다.

### 설치 옵션

마지막 `sh`를 아래처럼 바꾸면 원하는 항목만 설치할 수 있습니다.

| 설치 대상 | 명령 끝부분 |
| --- | --- |
| 데스크톱 앱만 | `sh -s -- --desktop` |
| CLI만 | `sh -s -- --cli` |
| Linux AppImage | `sh -s -- --appimage` |
| Linux RPM | `sh -s -- --rpm` |
| Linux DEB | `sh -s -- --deb` |

[최신 빌드](https://github.com/Fred-Ko/tailsync/releases/latest)에는 출시 후보 버전(RC)이 포함될 수 있습니다. 설치기는 같은 빌드의 `SHA256SUMS`와 다운로드한 파일을 대조합니다. 설치 전에 [스크립트](https://github.com/Fred-Ko/tailsync/blob/main/install.sh)를 확인할 수 있습니다.
