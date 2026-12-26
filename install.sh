#!/bin/sh
# macOS 및 Linux용 TailSync 설치 프로그램
# curl -fsSL https://github.com/Fred-Ko/tailsync/releases/latest/download/install.sh | sh
set -eu

case "${LC_ALL:-${LC_MESSAGES:-${LANG:-C}}}" in
    [Kk][Oo] | [Kk][Oo][_.@-]*) language=ko ;;
    *) language=en ;;
esac

message() {
    if [ "$language" = ko ]; then
        printf '%s\n' "$1"
    else
        printf '%s\n' "$2"
    fi
}

usage() {
    if [ "$language" = ko ]; then
        cat <<'HELP'
사용법  sh install.sh [--cli | --desktop | --appimage | --rpm | --deb] [--tag 태그 | --stable] [--prefix 절대경로]

기본값은 최신 데스크톱 앱과 CLI를 현재 사용자에게 함께 설치합니다.
  --cli       CLI만 ~/.local/bin/tailsync에 설치합니다.
  --desktop   Mac 앱(~/Applications) 또는 Linux 앱(~/.local)만 설치합니다.
  --appimage  Linux x86_64용 AppImage만 설치합니다.
  --rpm       Linux x86_64용 RPM을 rpm2archive와 tar로 풉니다.
  --deb       Linux x86_64용 DEB를 ar, tar, gzip으로 풉니다.
  --tag       릴리스 태그를 지정합니다. 예) --tag v1.0.0-rc.3+build.13
  --stable    최신 버전이 정식 버전일 때만 설치합니다.
  --prefix    bin, lib, share 또는 Applications를 둘 폴더를 지정합니다.

Linux ARM은 지원하지 않습니다. RPM과 DEB를 직접 풀어 실행하려면 GTK 3, WebKitGTK 4.1과 GStreamer가 필요합니다.
설치 과정에서 관리자 권한을 요청하거나 앱을 실행하지 않습니다.
HELP
    else
        cat <<'HELP'
Usage: sh install.sh [--cli | --desktop | --appimage | --rpm | --deb] [--tag TAG | --stable] [--prefix PATH]

Install the latest desktop app and CLI for the current user.
  --cli       Install only the CLI in ~/.local/bin/tailsync.
  --desktop   Install only the app in ~/Applications on macOS or ~/.local on Linux.
  --appimage  Install the Linux x86_64 AppImage.
  --rpm       Unpack the Linux x86_64 RPM with rpm2archive and tar.
  --deb       Unpack the Linux x86_64 DEB with ar, tar, and gzip.
  --tag       Select a release tag, for example --tag v1.0.0-rc.3+build.13.
  --stable    Install only if the latest release is stable.
  --prefix    Set an absolute path for bin, lib, share, or Applications.

Linux ARM is unsupported. RPM and DEB installs require GTK 3, WebKitGTK 4.1, and GStreamer.
The installer does not request administrator privileges or launch the app.
HELP
    fi
}

fail() {
    message "TailSync 설치 실패 · $1" "TailSync installation failed · $2" >&2
    exit 1
}

require() {
    command -v "$1" >/dev/null 2>&1 || fail "$1 명령이 필요합니다." "The $1 command is required."
}

check_target() {
    if [ -L "$1" ] || { [ -e "$1" ] && [ ! -f "$1" ]; }; then
        fail "설치 위치에 링크나 디렉터리가 있습니다. $1" "A link or directory already exists at $1."
    fi
}

cleanup() {
    if [ -n "$launcher" ]; then rm -f "$launcher"; fi
    if [ -n "$cli_stage" ]; then rm -rf "$cli_stage"; fi
    if [ -n "$stage" ]; then
        if [ -d "$stage/previous.app" ] && [ "$committed" != yes ]; then
            if [ -e "$target" ] || ! mv "$stage/previous.app" "$target"; then
                message "이전 앱을 보관했습니다. $stage/previous.app" "Previous app kept at $stage/previous.app." >&2
                stage=
            fi
        fi
        if [ -n "$stage" ]; then rm -rf "$stage"; fi
    fi
    rm -rf "$work"
}

fetch() {
    curl -qfsSL --proto '=https' --proto-redir '=https' --retry 3 \
        --connect-timeout 15 --max-time 300 "$@"
}

resolve_release() {
    # 최신 빌드가 설치 도중 바뀌어도 앱, CLI, 체크섬은 모두 같은 태그에서 받는다.
    if [ "$tag" = latest ]; then
        resolved=$(fetch --head --output /dev/null --write-out '%{url_effective}' "$repository/releases/latest") ||
            fail "최신 릴리스를 찾지 못했습니다." "Could not find the latest release."
        case "$resolved" in
            "$repository/releases/tag/"*) tag=${resolved#"$repository/releases/tag/"} ;;
            *) fail "최신 릴리스 주소를 확인할 수 없습니다." "Unexpected URL for the latest release." ;;
        esac
        tag=$(printf '%s\n' "$tag" | sed 's/%2[Bb]/+/g')
    fi
    case "$tag" in '' | *[!A-Za-z0-9.+-]*) fail "릴리스 태그를 확인하세요." "Invalid release tag." ;; esac
    awk -v tag="$tag" 'BEGIN {exit tag !~ /^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+build\.[0-9]+)?$/}' ||
        fail "릴리스 태그를 확인하세요." "Invalid release tag."
    version=${tag#v}
    version=${version%%+*}
    if [ "$stable" = yes ] && [ "$version" != "${version%%-*}" ]; then
        fail "최신 빌드($tag)는 정식 릴리스가 아닙니다." "The latest build ($tag) is not a stable release."
    fi
    base_url="$repository/releases/download/$tag"
    fetch --output "$work/SHA256SUMS" "$base_url/SHA256SUMS" || fail "체크섬 목록을 받을 수 없습니다." "Could not download SHA256SUMS."
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1"
    else
        shasum -a 256 <"$1"
    fi
}

download_asset() (
    # 요청한 파일 한 개만 검증한다. 목록에 적힌 경로를 파일 접근에 사용하지 않는다.
    expected=$(awk -v name="$1" '$2 == name {n++; if (NF == 2) print tolower($1)}
        END {exit n != 1}' "$work/SHA256SUMS") || fail "SHA256SUMS에 $1 항목이 없거나 중복됩니다." "Missing or duplicate entry for $1 in SHA256SUMS."
    case "$expected" in *[!0-9a-f]*) fail "SHA256SUMS의 체크섬 형식이 잘못됐습니다." "Malformed checksum in SHA256SUMS." ;; esac
    [ "${#expected}" -eq 64 ] || fail "SHA256SUMS의 체크섬 길이가 잘못됐습니다." "Invalid checksum length in SHA256SUMS."
    message "$1 다운로드 및 SHA-256 검증 중" "Downloading $1 and verifying SHA-256..."
    fetch --output "$work/$1" "$base_url/$1" || fail "$1 다운로드 오류" "Could not download $1."
    sum=$(sha256 "$work/$1") || fail "SHA-256 계산 오류" "Could not calculate the SHA-256 checksum."
    [ "${sum%% *}" = "$expected" ] || fail "$1 파일의 SHA-256이 SHA256SUMS와 다릅니다." "The SHA-256 checksum of $1 does not match SHA256SUMS."
)

prepare_cli() {
    name="TailSync_${version}_cli.zip"
    download_asset "$name"
    mkdir -p "$cli_dir"
    cli_stage=$(mktemp -d "$cli_dir/.tailsync.XXXXXXXX")
    unzip -p "$work/$name" "bin/tailsync-$platform" >"$cli_stage/tailsync"
    [ -s "$cli_stage/tailsync" ] || fail "CLI 실행 파일이 비어 있습니다." "The CLI executable is empty."
    chmod 755 "$cli_stage/tailsync"
}

check_mac_app() {
    binary="$1/Contents/MacOS/tailsync-desktop"
    if [ ! -f "$binary" ] || [ ! -x "$binary" ] || [ -L "$binary" ]; then
        fail "Mac 앱 실행 파일을 확인하세요. $1" "Invalid Mac app executable in $1."
    fi
    bundle=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist")
    [ "$bundle" = io.tailsync.desktop ] || fail "Mac 앱 식별자가 다릅니다. $1" "Unexpected bundle identifier in $1."
}

install_mac() {
    unzip -Z1 "$archive" >"$work/files"
    awk '!/^TailSync\.app\// || /(^|\/)\.\.(\/|$)/ { exit 1 }' "$work/files" ||
        fail "Mac 앱의 압축 경로가 잘못되었습니다." "Unexpected path inside the Mac app archive."
    ditto -x -k "$archive" "$stage"
    app="$stage/TailSync.app"
    check_mac_app "$app"
    if [ -d "$app/Contents/_CodeSignature" ]; then
        /usr/bin/codesign --verify --strict --all-architectures "$app" ||
            fail "Mac 앱의 코드 서명 검사를 통과하지 못했습니다." "The Mac app failed code signature verification."
    else
        message "이전 빌드에는 Mac 앱 번들 서명이 없어 SHA-256만 확인했습니다." "This older Mac app has no bundle signature. Only SHA-256 was verified." >&2
    fi
    if [ -e "$target" ]; then
        check_mac_app "$target"
        if /usr/sbin/lsof -t "$target/Contents/MacOS/tailsync-desktop" >/dev/null 2>&1; then
            fail "실행 중인 TailSync를 종료한 후 다시 설치하세요." "Quit TailSync and try again."
        fi
        mv "$target" "$stage/previous.app"
    fi
    mv "$app" "$target"
    committed=yes
}

stage_linux_package() {
    # 패키지의 설치 스크립트를 실행하지 않고 지정한 파일의 내용만 읽는다.
    case "$linux_format" in
        rpm)
            rpm2archive -n - <"$archive" >"$work/data.tar"
            usr=./usr
            ;;
        deb)
            ar p "$archive" data.tar.gz >"$work/data.tar"
            usr=usr
            ;;
    esac
    mkdir "$stage/gstreamer-1.0"
    tar -xOf "$work/data.tar" "$usr/bin/tailsync-desktop" >"$stage/tailsync-desktop"
    tar -xOf "$work/data.tar" "$usr/share/icons/hicolor/128x128/apps/tailsync-desktop.png" >"$stage/icon.png"
    tar -xOf "$work/data.tar" "$usr/lib/TailSync/gstreamer-1.0/libgsttauriasset.so" >"$stage/gstreamer-1.0/libgsttauriasset.so"
    for file in "$stage/tailsync-desktop" "$stage/icon.png" "$stage/gstreamer-1.0/libgsttauriasset.so"; do
        [ -s "$file" ] || fail "Linux 앱 파일이 비어 있습니다." "A required Linux app file is empty."
    done
}

install_linux() {
    if [ "$linux_format" = appimage ]; then
        cat "$archive" >"$stage/$program"
        launch="\"$target\""
        if [ ! -w /dev/fuse ]; then launch="env APPIMAGE_EXTRACT_AND_RUN=1 $launch"; fi
        if has_asset icon.png; then
            download_asset "TailSync_${version}_icon.png"
            cat "$work/TailSync_${version}_icon.png" >"$stage/icon.png"
            icon="$dir/icon.png"
        else
            # 별도 아이콘이 없던 이전 릴리스와 호환한다.
            icon=folder-sync
        fi
    else
        stage_linux_package
        launch="env \"GST_PLUGIN_PATH=$dir/gstreamer-1.0\" \"$target\""
        icon="$dir/icon.png"
    fi
    chmod 755 "$stage/$program"
    # 메뉴 폴더는 앱과 다른 파일시스템에 있을 수 있어 그 안에 임시 파일을 만든다.
    mkdir -p "$data/applications"
    launcher=$(mktemp "$data/applications/.tailsync.XXXXXXXX")
    # Desktop Entry의 Exec는 셸을 통하지 않는다. 공백을 포함한 절대 경로를 인용한다.
    cat >"$launcher" <<EOF
[Desktop Entry]
Type=Application
Name=TailSync
Exec=$launch
Icon=$icon
StartupWMClass=tailsync-desktop
Terminal=false
Categories=Utility;
EOF
    if [ "$linux_format" != appimage ]; then
        mkdir -p "$dir/gstreamer-1.0"
        mv -f "$stage/gstreamer-1.0/libgsttauriasset.so" "$dir/gstreamer-1.0/libgsttauriasset.so"
    fi
    if [ -s "$stage/icon.png" ]; then mv -f "$stage/icon.png" "$dir/icon.png"; fi
    mv -f "$stage/$program" "$target"
    mv -f "$launcher" "$data/applications/TailSync.desktop"
    launcher=
}

parse_options() {
    mode=both
    linux_format=
    prefix=
    stable=no
    tag=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --cli | --desktop | --appimage | --rpm | --deb)
                [ "$mode" = both ] || fail "설치 대상은 하나만 지정하세요." "Select only one installation target."
                mode=desktop
                case "$1" in
                    --cli) mode=cli ;;
                    --desktop) ;;
                    *) linux_format=${1#--} ;;
                esac
                ;;
            --prefix)
                case "${2:-}" in /*) prefix=$2 ;; *) fail "--prefix에 절대 경로를 지정하세요." "Specify an absolute path for --prefix." ;; esac
                shift
                ;;
            --stable | --tag | --version)
                [ -z "$tag" ] || fail "릴리스 옵션은 하나만 지정하세요." "Select only one release option."
                if [ "$1" = --stable ]; then
                    tag=latest
                    stable=yes
                else
                    [ -n "${2:-}" ] || fail "릴리스 태그를 지정하세요." "Specify a release tag."
                    tag=$2
                    shift
                fi
                ;;
            -h | --help)
                usage
                exit 0
                ;;
            *) fail "알 수 없는 옵션입니다. --help로 사용법을 확인하세요." "Unknown option. Run with --help for usage." ;;
        esac
        shift
    done
    tag=${tag:-latest}
}

has_asset() {
    awk -v name="TailSync_${version}_$1" '$2 == name {found=1} END {exit !found}' "$work/SHA256SUMS"
}

select_linux_package() {
    if [ -z "$linux_format" ]; then
        if [ -f /etc/redhat-release ] && has_asset x86_64.rpm &&
            command -v rpm2archive >/dev/null && command -v tar >/dev/null; then
            linux_format=rpm
        elif [ -f /etc/debian_version ] && has_asset amd64.deb &&
            command -v ar >/dev/null && command -v gzip >/dev/null && command -v tar >/dev/null; then
            linux_format=deb
        elif has_asset amd64.AppImage; then
            linux_format=appimage
        else
            # AppImage와 RPM을 제공하기 전 릴리스도 설치할 수 있다.
            linux_format=deb
        fi
    fi
    program=tailsync-desktop
    case "$linux_format" in
        appimage)
            program=TailSync.AppImage
            suffix=amd64.AppImage
            ;;
        rpm)
            require rpm2archive
            require tar
            suffix=x86_64.rpm
            ;;
        deb)
            require ar
            require tar
            require gzip
            suffix=amd64.deb
            ;;
    esac
    target="$dir/$program"
    check_target "$target"
}

select_platform() {
    case "$(uname -s)-$(uname -m)" in
        Darwin-arm64 | Darwin-aarch64) platform=macos-arm64 ;;
        Darwin-x86_64) platform=macos-x64 ;;
        Linux-x86_64 | Linux-amd64) platform=linux-x64 ;;
        *) fail "macOS(Apple Silicon, Intel)와 Linux(x86_64)를 지원합니다." "Supported platforms are macOS (Apple Silicon or Intel) and Linux (x86_64)." ;;
    esac
    if [ "$mode" != desktop ]; then
        require unzip
        cli_dir="${prefix:-$HOME/.local}/bin"
        check_target "$cli_dir/tailsync"
    fi
    if [ "$mode" = cli ]; then return; fi
    case "$platform" in
        macos-*)
            [ -z "$linux_format" ] || fail "AppImage, RPM, DEB는 Linux x86_64 전용입니다." "AppImage, RPM, and DEB require Linux x86_64."
            require ditto
            require unzip
            dir="${prefix:-$HOME}/Applications"
            target="$dir/TailSync.app"
            [ ! -L "$target" ] || fail "기존 Mac 앱이 심볼릭 링크입니다. $target" "The existing Mac app at $target is a symbolic link."
            if [ -e "$target" ]; then check_mac_app "$target"; fi
            suffix=universal-macos.zip
            ;;
        linux-*)
            data="${prefix:-$HOME/.local}/share"
            if [ -z "$prefix" ]; then
                case "${XDG_DATA_HOME:-}" in /*) data=$XDG_DATA_HOME ;; esac
            fi
            dir="${prefix:-$HOME/.local}/lib/TailSync"
            case "$dir" in
                *['":%\$`']* | *[[:cntrl:]]*) fail "Linux 앱 설치 경로에 특수 문자가 있습니다. --prefix를 지정하세요." "Unsupported character in the Linux installation path. Choose a different --prefix." ;;
            esac
            if [ -L "$dir" ] || [ -L "$dir/gstreamer-1.0" ]; then
                fail "Linux 앱 설치 폴더가 심볼릭 링크입니다. $dir" "The Linux installation directory contains a symbolic link at $dir."
            fi
            check_target "$dir/icon.png"
            check_target "$dir/gstreamer-1.0/libgsttauriasset.so"
            check_target "$data/applications/TailSync.desktop"
            ;;
    esac
}

install_desktop() {
    if [ "$platform" = linux-x64 ]; then select_linux_package; fi
    name="TailSync_${version}_$suffix"
    download_asset "$name"
    archive="$work/$name"
    mkdir -p "$dir"
    stage=$(mktemp -d "$dir/.tailsync.XXXXXXXX")
    case "$platform" in
        macos-*) install_mac ;;
        linux-*) install_linux ;;
    esac
    message "TailSync $tag 앱 설치 완료 · $target" "Installed TailSync $tag · $target"
}

main() {
    repository=https://github.com/Fred-Ko/tailsync
    parse_options "$@"
    select_platform
    require curl
    command -v sha256sum >/dev/null 2>&1 || require shasum
    launcher=
    cli_stage=
    stage=
    committed=no
    work=$(mktemp -d "${TMPDIR:-/tmp}/tailsync.XXXXXXXX")
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    resolve_release
    if [ "$mode" != desktop ]; then prepare_cli; fi
    if [ "$mode" != cli ]; then install_desktop; fi
    if [ "$mode" != desktop ]; then
        mv -f "$cli_stage/tailsync" "$cli_dir/tailsync"
        message "TailSync $tag CLI 설치 완료 · $cli_dir/tailsync" "Installed TailSync $tag CLI · $cli_dir/tailsync"
        case ":$PATH:" in *":$cli_dir:"*) ;; *) message "명령어로 실행하려면 PATH에 $cli_dir 경로를 추가하세요." "Add $cli_dir to your PATH to run tailsync." ;; esac
    fi
}

# 파이프로 받은 스크립트가 끝까지 도착한 뒤에만 설치한다.
main "$@"
