#!/bin/sh
# macOS 및 Linux용 TailSync 설치 프로그램
# curl -fsSn https://raw.githubusercontent.com/Fred-Ko/tailsync/main/install.sh | sh
# curl -fsS "$(gh api repos/Fred-Ko/tailsync/contents/install.sh -q.download_url)" | sh
set +x
set -eu

usage() {
    cat <<'HELP'
사용법  sh install.sh [--desktop | --appimage | --rpm | --deb] [--tag 태그 | --stable] [--prefix 절대경로]

기본값은 사전 릴리스를 포함해 최근 게시된 CLI를 ~/.local/bin/tailsync에 설치합니다.
  --desktop   CLI 대신 Mac 앱(~/Applications) 또는 Linux 앱(~/.local)을 설치합니다.
  --appimage  Linux x86_64용 AppImage를 설치합니다.
  --rpm       Linux x86_64용 RPM을 rpm2archive와 tar로 풉니다.
  --deb       Linux x86_64용 DEB를 ar, tar, gzip으로 풉니다.
  --tag       지정한 릴리스를 설치합니다. 예) --tag v1.0.0-rc.3+build.4
  --stable    최신 정식 릴리스만 설치합니다.
  --prefix    bin, lib, share 또는 Applications를 둘 폴더를 지정합니다.

비공개 저장소는 gh 로그인 또는 jq와 GitHub 인증(GH_TOKEN 또는 .netrc)이 필요합니다.
Linux 앱은 배포판에 맞는 형식을 자동으로 선택합니다. Linux ARM은 지원하지 않습니다.
RPM과 DEB를 직접 풀어 실행하려면 GTK 3, WebKitGTK 4.1과 GStreamer가 필요합니다.
설치 과정에서 관리자 권한을 요청하거나 앱을 실행하지 않습니다.
HELP
}

fail() {
    printf 'TailSync 설치 실패 · %s\n' "$*" >&2
    exit 1
}

require() {
    command -v "$1" >/dev/null 2>&1 || fail "$1 명령이 필요합니다."
}

check_target() {
    if [ -L "$1" ] || { [ -e "$1" ] && [ ! -f "$1" ]; }; then
        fail "설치 위치에 링크나 디렉터리가 있습니다. $1"
    fi
}

cleanup() {
    if [ -n "$launcher" ]; then rm -f "$launcher"; fi
    if [ -n "$stage" ]; then rm -rf "$stage"; fi
    if [ -n "$work" ]; then rm -rf "$work"; fi
}

# 인증 헤더는 표준 입력으로만 전달한다. 다른 호스트로 인증을 넘기지 않는다.
download() {
    if [ "$client" = gh ]; then
        gh api --hostname github.com -H "Accept: $2" "$api/$1" >"$3"
    else
        set -- --proto '=https' --connect-timeout 15 --max-time 300 \
            -H "Accept: $2" -o "$3" "https://api.github.com/$api/$1"
        if [ -n "$token" ]; then
            printf 'Authorization: Bearer %s\n' "$token" | curl -qfsSL -H @- "$@"
        else
            curl -qfsSL --netrc-optional "$@"
        fi
    fi
}

release() {
    # /latest는 사전 릴리스를 제외한다. 초안은 태그로 지정해도 설치하지 않는다.
    filter='if type == "array" then map(select(.draft == false and .published_at != null))
        | max_by([.published_at, .id]) else . end
        | select(.draft == false and .published_at != null)
        | .tag_name, (.assets[] | select(.state == "uploaded") | [.name, .id, .digest] | @tsv)'
    if [ "$endpoint" = releases/latest ]; then
        filter="select(.prerelease == false) | $filter"
    fi
    if [ "$client" = gh ]; then
        gh api --hostname github.com "$api/$endpoint" --jq "$filter" >"$work/release"
    else
        download "$endpoint" application/vnd.github+json "$work/release.json" || return 1
        jq -r "$filter" "$work/release.json" >"$work/release"
    fi
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum <"$1"
    else
        shasum -a 256 <"$1"
    fi
}

asset() (
    entry=$(awk -F '\t' -v name="$1" '$1 == name { n++; print $2, $3 } END { exit n != 1 }' \
        "$work/release") || fail "릴리스에서 $1 파일을 하나로 특정할 수 없습니다."
    id=${entry%% *}
    case "$id" in '' | *[!0-9]*) fail "$1 파일 식별자가 잘못되었습니다." ;; esac
    download "releases/assets/$id" application/octet-stream "$work/$1" || fail "$1 다운로드 오류"
    sum=$(sha256 "$work/$1") || fail "SHA-256 계산 오류"
    hash=${sum%% *}
    [ "sha256:$hash" = "${entry#* }" ] || fail "$1 파일이 GitHub의 SHA-256과 다릅니다."
    if [ "$1" != SHA256SUMS ]; then
        awk -v hash="$hash" -v name="$1" '$2 == name { n++; ok = ("sha256:" $1 == "sha256:" hash && NF == 2) }
            END { exit !(n == 1 && ok) }' "$work/SHA256SUMS" || fail "$1 파일이 SHA256SUMS와 다릅니다."
    fi
)

install_cli() {
    unzip -p "$archive" "bin/tailsync-$platform" >"$stage/tailsync"
    [ -s "$stage/tailsync" ] || fail "CLI 실행 파일이 비어 있습니다."
    chmod 755 "$stage/tailsync"
    mv -f "$stage/tailsync" "$target"
}

install_mac() {
    unzip -Z1 "$archive" >"$work/files"
    awk '!/^TailSync\.app\// || /(^|\/)\.\.(\/|$)/ { exit 1 }' "$work/files" ||
        fail "Mac 앱의 압축 경로가 잘못되었습니다."
    ditto -x -k "$archive" "$stage"
    app="$stage/TailSync.app"
    [ -x "$app/Contents/MacOS/tailsync-desktop" ] || fail "Mac 앱 실행 파일이 없습니다."
    bundle=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")
    [ "$bundle" = io.tailsync.desktop ] || fail "Mac 앱 식별자가 다릅니다."
    if [ -d "$app/Contents/_CodeSignature" ]; then
        /usr/bin/codesign --verify --strict --all-architectures "$app" ||
            fail "Mac 앱의 코드 서명 검사를 통과하지 못했습니다."
    else
        printf '이전 빌드에는 Mac 앱 번들 서명이 없어 SHA-256만 확인했습니다.\n' >&2
    fi
    mv "$app" "$target"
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
        [ -s "$file" ] || fail "Linux 앱 파일이 비어 있습니다."
    done
}

install_linux() {
    if [ "$linux_format" = appimage ]; then
        cat "$archive" >"$stage/$program"
        launch="\"$target\""
        if [ ! -w /dev/fuse ]; then launch="env APPIMAGE_EXTRACT_AND_RUN=1 $launch"; fi
        icon=folder-sync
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
        mv -f "$stage/icon.png" "$dir/icon.png"
        mv -f "$stage/gstreamer-1.0/libgsttauriasset.so" "$dir/gstreamer-1.0/libgsttauriasset.so"
    fi
    mv -f "$stage/$program" "$target"
    mv -f "$launcher" "$data/applications/TailSync.desktop"
    launcher=
}

parse_options() {
    mode=cli
    linux_format=
    prefix=
    endpoint=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --desktop) mode=desktop ;;
            --appimage | --rpm | --deb)
                [ -z "$linux_format" ] || fail "Linux 설치 형식은 하나만 지정하세요."
                linux_format=${1#--}
                mode=desktop
                ;;
            --prefix)
                case "${2:-}" in /*) prefix=$2 ;; *) fail "--prefix에 절대 경로를 지정하세요." ;; esac
                shift
                ;;
            --stable | --tag)
                [ -z "$endpoint" ] || fail "--stable과 --tag 중 하나만 지정하세요."
                endpoint=releases/latest
                if [ "$1" = --tag ]; then
                    case "${2:-}" in '' | .* | -* | *[!A-Za-z0-9._+-]*) fail "릴리스 태그를 확인하세요." ;; esac
                    endpoint="releases/tags/$2"
                    shift
                fi
                ;;
            -h | --help)
                usage
                exit 0
                ;;
            *) fail "알 수 없는 옵션입니다. --help로 사용법을 확인하세요." ;;
        esac
        shift
    done
    endpoint=${endpoint:-releases?per_page=100}
}

has_asset() {
    awk -F '\t' -v name="TailSync_${version}_$1" '$1 == name {found=1} END {exit !found}' "$work/release"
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
        *) fail "macOS(Apple Silicon, Intel)와 Linux(x86_64)를 지원합니다." ;;
    esac
    case "$mode-$platform" in
        cli-*)
            require unzip
            dir="${prefix:-$HOME/.local}/bin"
            target="$dir/tailsync"
            suffix=cli.zip
            ;;
        desktop-macos-*)
            [ -z "$linux_format" ] || fail "AppImage, RPM, DEB는 Linux x86_64 전용입니다."
            require ditto
            require unzip
            dir="${prefix:-$HOME}/Applications"
            target="$dir/TailSync.app"
            [ ! -e "$target" ] || fail "기존 앱을 종료하고 $target 파일을 다른 곳으로 옮긴 뒤 다시 실행하세요."
            suffix=universal-macos.zip
            ;;
        desktop-linux-*)
            data="${prefix:-$HOME/.local}/share"
            if [ -z "$prefix" ]; then
                case "${XDG_DATA_HOME:-}" in /*) data=$XDG_DATA_HOME ;; esac
            fi
            dir="${prefix:-$HOME/.local}/lib/TailSync"
            case "$dir" in
                *['":%\$`']* | *[[:cntrl:]]*) fail "Linux 앱 설치 경로에 특수 문자가 있습니다. --prefix를 지정하세요." ;;
            esac
            if [ -L "$dir" ] || [ -L "$dir/gstreamer-1.0" ]; then
                fail "Linux 앱 설치 폴더가 심볼릭 링크입니다. $dir"
            fi
            check_target "$dir/icon.png"
            check_target "$dir/gstreamer-1.0/libgsttauriasset.so"
            check_target "$data/applications/TailSync.desktop"
            return
            ;;
    esac
    check_target "$target"
}

main() {
    api=repos/Fred-Ko/tailsync
    parse_options "$@"
    select_platform
    command -v sha256sum >/dev/null 2>&1 || require shasum
    client=gh
    if ! command -v gh >/dev/null 2>&1 ||
        { [ -r "$HOME/.netrc" ] && ! gh auth token --hostname github.com >/dev/null 2>&1; }; then
        client=curl
        require curl
        require jq
        token=${GH_TOKEN:-${GITHUB_TOKEN:-}}
        case "$token" in *[!A-Za-z0-9._=-]*) fail "GitHub 토큰 형식을 확인하세요." ;; esac
    fi
    launcher=
    stage=
    work=$(mktemp -d "${TMPDIR:-/tmp}/tailsync.XXXXXXXX")
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    if ! release || [ ! -s "$work/release" ]; then
        if [ "$endpoint" = releases/latest ]; then
            fail "정식 릴리스를 찾지 못했습니다. 읽기 권한을 확인하거나 --stable을 빼고 사전 릴리스를 포함하세요."
        fi
        fail "게시된 릴리스와 저장소 읽기 권한을 확인하세요. 비공개 저장소는 gh 로그인 또는 GH_TOKEN이 필요합니다."
    fi
    tag=$(head -n 1 "$work/release")
    case "$tag" in '' | *[!A-Za-z0-9._+-]*) fail "설치할 릴리스를 찾지 못했습니다." ;; esac
    case "$endpoint" in releases/tags/*) [ "$endpoint" = "releases/tags/$tag" ] || fail "요청한 태그와 다릅니다." ;; esac
    version=${tag#v}
    version=${version%%+*}
    if [ "$mode-$platform" = desktop-linux-x64 ]; then select_linux_package; fi
    name="TailSync_${version}_$suffix"
    printf 'TailSync %s · %s 다운로드 및 SHA-256 검증 중\n' "$tag" "$name"
    asset SHA256SUMS
    asset "$name"
    archive="$work/$name"
    mkdir -p "$dir"
    stage=$(mktemp -d "$dir/.tailsync.XXXXXXXX")
    case "$mode-$platform" in
        cli-*) install_cli ;;
        desktop-macos-*) install_mac ;;
        desktop-linux-*) install_linux ;;
    esac
    printf 'TailSync %s 설치 완료 · %s\n' "$tag" "$target"
    if [ "$mode" = cli ]; then
        case ":$PATH:" in *":$dir:"*) ;; *) printf '명령어로 실행하려면 PATH에 %s 경로를 추가하세요.\n' "$dir" ;; esac
    fi
}

# 파이프로 받은 스크립트가 끝까지 도착한 뒤에만 설치한다.
main "$@"
