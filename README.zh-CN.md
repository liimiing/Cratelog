# Cratelog

[English](README.md) · **简体中文** · [下载 Windows 和 macOS 版本](https://github.com/liimiing/Cratelog/releases/latest)

Cratelog 是用 Rust 和 GPUI 编写的桌面音乐播放器，适合按专辑文件夹管理收藏。打开音乐目录就能播放，封面、曲目标记、评分和评论都可以跟随专辑保存。本地播放无需注册账号或搭建服务器。

![Cratelog 的唱机视图、专辑封面和实时双声道频谱](docs/Cratelog1.png)

![Cratelog 的专辑目录、双声道频谱、封面和曲目表](docs/Cratelog.png)

**[1.0.1 更新](https://github.com/liimiing/Cratelog/releases/tag/v1.0.1)** 修复了在部分移动硬盘上保存评分和评论时出现的错误 45。播放器会先在本机保存恢复副本，写入后回读校验，确认成功再清理副本。批量编辑标签时，请在本机为音频文件预留临时空间。

## 安装

| 平台 | 下载文件 | 操作 |
| --- | --- | --- |
| Windows x64 首次使用 | **Cratelog-1.0.1-win64.zip** | 完整解压到可写目录，按下文放好播放工具，再启动 `Cratelog.exe`。 |
| Windows x64 更新 | **Cratelog-1.0.1-win64.exe** | 退出 Rust 版播放器，将下载文件改名为 `Cratelog.exe` 后替换原程序。保留 `assets`、`runtime` 和 `state`。 |
| Apple 芯片 Mac | **Cratelog-1.0.1-arm64.dmg** | 将 Cratelog 拖入“应用程序”。双击镜像里的依赖安装脚本，或运行 `brew install mpv ffmpeg`。 |
| Intel Mac | [从源码构建](#从源码构建) | 在 Intel Mac 上用本机工具链编译。 |

Windows 首次使用请下载 x64 版 [mpv](https://mpv.io/installation/) 和 [FFmpeg](https://ffmpeg.org/download.html)，分别放到主程序旁边的 `runtime/mpv.exe` 和 `runtime/ffmpeg.exe`。如果下载的版本需要 DLL，也请保留。ZIP 包内含界面资源，单个 EXE 供已有运行环境的用户更新。

Mac 版使用临时签名，未经 Apple 公证。若系统阻止打开，也可以在本机从源码构建。

## 第一次使用

1. 点击 **Music folder（音乐根目录）**，在左侧选择专辑，双击曲目播放。点击曲目表头可切换文件名和标签曲名。在 **Settings → General → Language** 中可以选择简体中文等 12 种界面语言。
2. 点击唱机按钮切换视图，在频谱上定位播放进度。双击封面浏览专辑图片，可以翻页、平移和缩放。
3. 按 Ctrl 或 Command 点选多首曲目，按 Shift 连选。在 Windows 按 **Alt+3**，Mac 按 **Option+3** 编辑标签。批量编辑保留每首歌的轨号和曲名。
4. 为专辑打分、写评论，或将曲目标记为重点、入选。Discogs 整理器支持单次查询和任意多选文件夹批量查询。

**批量整理前建议备份。** 编辑标签会修改音频文件。Discogs 图片通过验证后会覆盖同名的 `cover.jpg` 和 `image_XX.jpg`。专辑资料、评分和标记分别保存在专辑目录的 `album_info.json` 和 `.cratelog.json` 中。

## 可选服务

- **Discogs 和 Last.fm**。设置个人令牌后可以检索发行版本、下载图片。授权 Last.fm 后可以记录收听历史。
- **AI 资讯汇编**。支持 OpenAI 兼容接口、Responses、Anthropic 和 Gemini。专辑查询会发送给所选服务，返回内容保存到 `AI-Info.md`，可用内置 Markdown 阅读器打开。联网搜索能力和费用取决于服务商及模型。
- **自建网站**。同步专辑资料、曲目标记、评论、图片和文档。遇到版本冲突时可逐项比较后合并。参见 [PHP 部署说明](docs/WEB.md)。
- Windows 默认在 `state/` 保存个人配置，Mac 使用 `~/Library/Application Support/Cratelog GPUI/`。请勿分享这些目录。

## 从源码构建

使用支持 Rust 2024 的稳定工具链。首次编译需要联网下载依赖。

**Windows** 需安装 Visual Studio C++ 构建工具、Windows SDK 和 Rust MSVC。在开发者 PowerShell 中进入项目根目录，将播放工具放入 `runtime/` 后运行以下命令。

```powershell
.\build.ps1
cargo test --locked
.\portable.ps1
```

构建脚本生成开发版程序，便携版脚本将程序、资源和播放工具复制到 `portable/`。再次打包会保留该目录已有的个人设置。

**macOS** 需安装 Xcode 命令行工具、Rust、mpv 和 FFmpeg。运行 `bash build.sh` 生成 DMG，运行 `bash build.sh --install` 安装到本机。也可以分别双击 `Build-DMG.command` 和 `Build-Mac.command`。详见 [Mac 构建说明](macOS/README.md)。

## 许可

版权所有 © 2026 HITLIKE。项目沿用 [GPL-3.0-only](LICENSE)，另见[第三方组件说明](THIRD_PARTY_NOTICES.md)。音乐、封面及第三方元数据的权利归各自权利人所有。Cratelog 与 Discogs、Last.fm 无隶属关系。
