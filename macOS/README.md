# Cratelog for macOS

这个源码包在 Mac 上构建本机架构的应用程序。Apple 芯片和 Intel Mac 请分别在对应机器上构建。无需 Python 或 Tk。

1. 解压后进入 Cratelog-Mac 文件夹。首次构建需要苹果开发工具、支持 Rust 2024 的稳定版 Rust、mpv 和 FFmpeg。缺少苹果开发工具时在终端运行 `xcode-select --install`。已安装 Homebrew 的用户可用 `brew install rust mpv ffmpeg` 补齐缺失的工具。已有 rustup 的用户可沿用现有稳定工具链。
2. 双击 Build-Mac.command。也可在终端输入 `bash `，把该脚本拖入终端后按回车。脚本先运行测试，随后编译、生成图标并在本机临时签名。首次构建需要网络。若报错，请保留终端最后的输出。
3. 签名验证成功后，脚本自动安装到 /Applications/Cratelog.app。如果旧版正在运行，请按 Command+Q 退出，安装会自动继续。每次构建都会使用新的 dist/mac.* 子目录，保留新版本和被替换的 Cratelog.app.backup。需要回退时退出程序，将备份改名为 Cratelog.app 后放回「应用程序」。若无写入权限，可手动拖入新版本并按系统提示授权。运行时需保留本机 mpv 和 FFmpeg，播放器会查找 /opt/homebrew/bin 和 /usr/local/bin。

首次启动时，程序从 ~/Library/Application Support/Cratelog 复制 cratelog_settings.json 和 config.json 到同级的 Cratelog GPUI 目录，已有文件不会被替换。旧版程序和配置可继续保留。请勿同时编辑同一张专辑。Windows 上的盘符路径和 DPAPI 加密凭据无法直接用于 Mac，需重新选择音乐根目录并按需重新授权。

## 双击时提示没有执行权限

请在 Mac 本地解压原始 ZIP，避免在 Windows 解压后逐个传送脚本。若执行权限丢失，在终端输入 `/bin/bash `（末尾有一个空格），把源码里的 build.sh 拖入终端并按回车。它会尝试为当前用户恢复构建入口的执行权限，随后生成 DMG。若源码目录不可写，将完整源码文件夹复制到个人主目录再试。此方法只处理文件权限，不会改变系统安全设置。

## 生成 DMG

双击 Build-DMG.command，或在源码目录的终端运行 `bash build.sh`。两种方式都不会替换已安装的程序。运行前需要第 1 步的工具。构建完成后，脚本会校验镜像、只读挂载、校验应用签名和安装快捷方式，然后在 Finder 中选中生成的文件。每次输出到独立的 `dist/mac.XXXXXXXX/Cratelog-版本号-架构.dmg`。

打开镜像，将 Cratelog.app 拖到 Applications。首次使用时，双击镜像内的「请双击安装 mpv 和 FFmpeg.command」。它会检查工具能否运行，并通过 Homebrew 联网安装缺少的工具。如果尚未安装 Homebrew，请阅读终端提示，输入 y 并按回车确认。安装过程可能需要管理员密码和 Apple 命令行工具。两个工具均可正常启动时会提示完成。镜像不包含配置、密钥或音乐库。脚本使用本机临时签名，没有 Developer ID 签名或 Apple 公证，其他 Mac 可能会阻止打开。双击 Build-Mac.command 或运行 `bash build.sh --install` 仍可直接安装本机版本。

## 验收

从播放器专辑菜单和 Discogs 文件整理分别打开单次查询，检查双栏、曲目、回车重查、Esc 返回。确认唱机切换、低电平频谱、Option+3、图片和 Markdown 独立窗口可用。正式写入前可用测试专辑副本试验。

此包没有携带账号、密钥、音乐文件或预编译程序。当前仅完成 Windows 上的回归测试、构建脚本语法和归档检查，macOS 编译与运行需在 Mac 上验证。

## 频谱诊断

原生频谱每秒分析 60 次。屏幕刷新时按实际时间在相邻柱高之间插值。完全被遮挡或最小化时暂停频谱分析，恢复显示时跟随播放进度。需要测量时，退出播放器后双击 Spectrum-Mac.command，保持播放器可见并播放至少 15 秒。也可在终端运行以下命令。

```sh
CRATELOG_SPECTRUM_STATS=1 /Applications/Cratelog.app/Contents/MacOS/Cratelog
```

每 120 次不同的频谱绘制输出一次统计，browser renders 表示目录和曲目区重建次数，empty reads 表示到期但没有分析数据的读取次数，skipped analyses 表示为追赶播放位置跳过的分析帧数。时间统计，包括平均绘制率以及帧间隔的中位数、95 分位数和最大值。它反映 GPUI 绘制，不代表显示器最终呈现帧率。平常双击打开不会记录。
