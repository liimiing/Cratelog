#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
mode=${1:---dmg}
if (( $# > 1 )) || [[ "$mode" != --dmg && "$mode" != --install ]]; then
    echo "用法：bash build.sh [--dmg | --install]" >&2
    exit 2
fi
if [[ $(uname -s) != Darwin ]]; then
    echo '请在 Mac 上运行这个脚本。'
    exit 1
fi
# File transfers can strip the executable bit. A first run via bash can restore it.
for script in build.sh Build-Mac.command Build-DMG.command Spectrum-Mac.command; do
    if [[ -f "$script" && ! -L "$script" && ! -x "$script" ]]; then
        chmod u+x "$script" || echo "无法恢复 $script 的执行权限，仍可用 bash 运行。" >&2
    fi
done
if [[ ! -w "$PWD" ]]; then
    echo "源码目录不可写。请将源码复制到个人主目录，再运行 bash build.sh。" >&2
    exit 1
fi
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
if ! xcrun --find clang >/dev/null 2>&1; then
    echo '请先在终端运行 xcode-select --install，安装完成后重新运行此脚本。'
    exit 1
fi
for resource in macOS/Info.plist assets/cratelog.png assets/icons/*.png; do
    if [[ ! -s "$resource" ]]; then
        echo "缺少打包文件 $PWD/$resource，请从完整源码包补齐后再运行。" >&2
        exit 1
    fi
done
plutil -lint macOS/Info.plist
missing=()
for tool in mpv ffmpeg; do
    if ! command -v "$tool" >/dev/null; then missing+=("$tool"); fi
done
if ! command -v cargo >/dev/null || ! command -v rustc >/dev/null; then missing+=(rust); fi
if (( ${#missing[@]} )); then
    echo "缺少构建或播放工具。安装 Homebrew 后可在终端运行 brew install ${missing[*]}"
    exit 1
fi
echo "正在为 $(uname -m) 构建 Cratelog，首次构建需要联网下载 Rust 依赖。"
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked
cargo build --locked --release
mkdir -p "$PWD/dist"
out="$(mktemp -d "$PWD/dist/mac.XXXXXXXX")"
app="$out/Cratelog.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/assets/icons"
install -m 755 "$CARGO_TARGET_DIR/release/cratelog" "$app/Contents/MacOS/Cratelog"
cp macOS/Info.plist "$app/Contents/Info.plist"
cp assets/cratelog.png "$app/Contents/Resources/assets/"
cp assets/icons/*.png "$app/Contents/Resources/assets/icons/"
for icon in assets/icons/*.png; do
    cmp "$icon" "$app/Contents/Resources/$icon"
done
iconset="$out/Cratelog.iconset"
mkdir -p "$iconset"
for n in 16 32 128 256 512; do
    sips -z "$n" "$n" assets/cratelog.png --out "$iconset/icon_${n}x${n}.png" >/dev/null
    sips -z "$((2*n))" "$((2*n))" assets/cratelog.png --out "$iconset/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Cratelog.icns"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
if [[ "$mode" == --dmg ]]; then
    version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")"
    arch="$(lipo -archs "$app/Contents/MacOS/Cratelog")"
    if [[ ! "$version" =~ ^[0-9]+([.][0-9]+)*$ || -z "$arch" ]]; then
        echo "无法确定应用版本或架构。" >&2
        exit 1
    fi
    filename="Cratelog-$version-${arch// /-}.dmg"
    # Only these four entries go into the disk image.
    payload="$out/volume"
    mount="$out/check"
    mkdir "$payload" "$mount"
    mv "$app" "$payload/Cratelog.app"
    app="$payload/Cratelog.app"
    ln -s /Applications "$payload/Applications"
    helper="请双击安装 mpv 和 FFmpeg.command"
    cat >"$payload/$helper" <<'INSTALL_MEDIA'
#!/bin/bash
set -euo pipefail
cd "$HOME"
export PATH="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
finish() {
    local result=$?
    trap - EXIT
    if (( result != 0 )); then
        echo "安装未完成。请查看上面的错误，确认网络和磁盘空间后重新双击安装。" >&2
    fi
    if [[ -t 0 ]]; then
        read -r -p "按回车键结束…" _ || true
    fi
    exit "$result"
}
trap finish EXIT
echo "Cratelog · 正在检查 mpv 和 FFmpeg"
missing=()
if ! mpv --version >/dev/null 2>&1; then missing+=(mpv); fi
if ! ffmpeg -version >/dev/null 2>&1; then missing+=(ffmpeg); fi
if (( ${#missing[@]} )); then
    echo "需要联网安装 ${missing[*]}"
    if ! command -v brew >/dev/null; then
        echo "本机缺少 Homebrew。将从 brew.sh 指定的官方来源下载安装脚本。"
        echo "可能需要管理员密码和 Apple 命令行工具。输入密码时终端不显示字符。"
        read -r -p "是否安装 Homebrew 并继续？[y/N] " answer
        case "$answer" in
            y|Y|yes|YES) ;;
            *) echo "已取消，未执行安装。"; exit 0 ;;
        esac
        installer="$(/usr/bin/curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
        [[ -n "$installer" ]]
        /bin/bash -c "$installer"
        hash -r
    fi
    brew install "${missing[@]}"
    hash -r
fi
mpv --version >/dev/null
ffmpeg -version >/dev/null
echo "mpv 和 FFmpeg 均可正常启动。现在可以打开 Cratelog 了。"
INSTALL_MEDIA
    chmod 755 "$payload/$helper"
    /bin/bash -n "$payload/$helper"
    cat >"$payload/安装说明.txt" <<EOF
Cratelog $version ($arch)

请将 Cratelog.app 拖到 Applications（应用程序）后再打开。
首次运行前双击「请双击安装 mpv 和 FFmpeg.command」。已安装的工具会自动跳过。
若双击提示没有执行权限，在终端输入 /bin/bash 和一个空格，将该 .command 文件拖入终端，按回车。
需要联网，若缺少 Homebrew，将在征得同意后安装。
本地构建使用临时签名，未经 Apple 公证。

Drag Cratelog.app to Applications before launching.
Double-click the .command file to install missing media tools via Homebrew. Internet access is required for installation.
This local build is ad-hoc signed and has not been notarized by Apple.
EOF
    echo "正在创建并验证 $filename"
    image="$out/unverified.dmg"
    hdiutil create -volname Cratelog -fs HFS+ -format UDZO -srcfolder "$payload" "$image"
    hdiutil verify "$image"
    hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mount" "$image"
    trap 'hdiutil detach "$mount" >/dev/null || echo "请手动推出 $mount" >&2' EXIT
    [[ -x "$mount/Cratelog.app/Contents/MacOS/Cratelog" && -s "$mount/安装说明.txt" ]]
    [[ -x "$mount/$helper" ]]
    cmp "$payload/$helper" "$mount/$helper"
    [[ "$(readlink "$mount/Applications")" == /Applications ]]
    codesign --verify --strict "$mount/Cratelog.app"
    cmp "$mount/Cratelog.app/Contents/MacOS/Cratelog" "$app/Contents/MacOS/Cratelog"
    hdiutil detach "$mount"
    trap - EXIT
    rmdir "$mount"
    mv "$image" "$out/$filename"
    echo "DMG 已生成并验证：$out/$filename"
    open -R "$out/$filename" 2>/dev/null || true
    exit 0
fi

dest="/Applications/Cratelog.app"
echo "构建完成，正在安装到 $dest"
if [[ -L "$dest" ]] || { [[ -e "$dest" ]] && [[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$dest/Contents/Info.plist" 2>/dev/null || true)" != "com.like-mix.cratelog.gpui" ]]; }; then
    echo "同名项目是链接或应用标识不匹配，已保留原件。新版本位于 $app" >&2
    exit 1
fi
if pgrep -f '^/Applications/Cratelog[.]app/Contents/MacOS/Cratelog([[:space:]]|$)' >/dev/null; then
    echo "请先在 Cratelog 中按 Command+Q 退出，脚本会自动继续安装。"
    while pgrep -f '^/Applications/Cratelog[.]app/Contents/MacOS/Cratelog([[:space:]]|$)' >/dev/null; do sleep 1; done
fi

stage=""
finish_install() {
    local status=$?
    trap - EXIT
    if [[ -n "$stage" ]]; then
        if [[ -d "$stage/previous.app" ]]; then
            if [[ ! -e "$dest" && ! -L "$dest" ]]; then
                mv "$stage/previous.app" "$dest" || echo "请手动恢复旧版 $stage/previous.app" >&2
            else
                mv "$stage/previous.app" "$out/Cratelog.app.backup" || echo "旧版保留在 $stage/previous.app" >&2
            fi
        fi
        if [[ -d "$stage/new.app" ]]; then
            mv "$stage/new.app" "$out/failed.app" || echo "未安装的副本位于 $stage/new.app" >&2
        fi
        rmdir "$stage" 2>/dev/null || true
    fi
    if (( status != 0 )); then
        echo "自动安装未完成，请检查「应用程序」写入权限。已签名的新版本位于 $app" >&2
    fi
    exit "$status"
}
trap finish_install EXIT
stage="$(mktemp -d "/Applications/.Cratelog.XXXXXXXX")"
ditto "$app" "$stage/new.app"
codesign --verify --strict "$stage/new.app"
if [[ -d "$dest" ]]; then
    mv "$dest" "$stage/previous.app"
fi
mv "$stage/new.app" "$dest"
echo "安装完成。下次从「应用程序」打开 Cratelog 即可。"
