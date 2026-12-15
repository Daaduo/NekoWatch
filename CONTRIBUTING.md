# 开发与提交

本项目使用 Rust 2024、egui、Win32 和 Direct2D。仓库保留 `clash-node-watch` 包名，一个后台程序负责监测和托盘，一个管理程序负责设置与历史分析。模块索引见[图文手册末尾](docs/USAGE.md#开发与构建)。

## 在 Windows x64 构建

安装 Rust stable、rustfmt、Clippy 和与目标匹配的链接工具。本版验证环境为 Rust 1.100.1、`x86_64-pc-windows-gnu`、MinGW-w64 和 Inno Setup 7.1.1。GNU 构建需要 `windres.exe`，可放在 PATH 中或通过 `WINDRES` 指定。使用 MSVC 时需要 Windows SDK 的 `rc.exe` 和 MSVC 链接工具。

在仓库根目录打开 PowerShell。首次构建需要下载 Cargo.lock 锁定的依赖。已有完整缓存时可以离线构建。

```powershell
.\build.ps1 -TestOnly
.\build.ps1
```

第一条命令检查格式、运行 Clippy 和测试。第二条命令包含相同检查，并在 `target\release` 生成 `ClashNodeWatchRust.exe` 和 `ClashNodeWatchUI.exe`。测试默认使用内置样例，无需启动 Clash 或填写真实订阅。

如需只读预览，可运行以下命令。程序会在构建目录下创建开发用的 `data` 和 `logs`。没有历史数据时图表为空。

```powershell
Start-Process -FilePath '.\target\release\ClashNodeWatchUI.exe' -ArgumentList '--preview'
```

同一用户下管理端是单实例。若已有管理窗口，请先关闭它再打开预览。请勿同时运行两份监测后台。

## 提交前检查

1. 修改策略时，请补充连续异常、无健康备选或恢复场景的测试。修改托盘时，在深浅色任务栏上核对图标与悬停文字。
2. 修改说明或界面截图后，运行下列命令生成离线手册。图片使用示例名单，确认无个人订阅、用户名和真实路径。

```powershell
.\scripts\guide.ps1 -OutFile .\target\Guide.html
git status --short
git diff --cached --stat
git diff --cached --check
```

3. 不提交真实配置、订阅、日志、导出文件、数据库、私钥、工具链和构建产物。示例配置使用 `REPLACE_ME`，默认关闭监测。
4. 更换依赖时同步提交 `Cargo.lock`。在安装了 Cargo 的 PowerShell 中执行 `.\scripts\notices.ps1`，人工核对新增依赖、许可证和字体。脚本按 Windows GNU 目标整理第三方文本，切换发行目标时也要核对相应依赖。

## 在本机打包

需要 Inno Setup 7 和简体中文语言文件。使用 PATH 内的 `ISCC.exe`，或传入 `-Compiler` 指定编译器。只在已完成相同版本的 Release 构建后使用 `-SkipBuild`。

```powershell
.\scripts\package.ps1
```

安装版、便携版和 SHA-256 校验值写入 `dist`。核对包内包含离线手册、GPL 许可证和第三方声明。安装和迁移测试应使用独立的可写目录，避免影响现有后台和登录项。

分发前从对应提交导出源码。下面的命令适用于已提交且工作区干净的 3.4.0。请将源码包与匹配的二进制放在同一下载位置，同时保留许可证、依赖锁定文件和构建脚本。

```powershell
git archive --format=zip --prefix=NekoWatch-3.4.0/ --output=dist/NekoWatch-3.4.0-Source.zip HEAD
```

## GitHub Actions 与版本发布

工作流位于 `.github/workflows/windows.yml`。面向 main 的拉取请求及手动运行只构建测试产物，保留 7 天。只有推送符合规则的版本标签才运行发布任务。构建任务只读仓库，发布任务通过 GitHub 提供的短期令牌写入 Release。无需在仓库中存储个人令牌。

1. 在 `Cargo.toml` 设置下一个稳定版本，更新 `Cargo.lock`、第三方声明、变更记录和手册。版本格式为三段十进制数字，每段在 0 至 65535 之间。
2. 在干净的提交上运行 `.\build.ps1`，再运行 `.\scripts\release.ps1`。检查 `dist/release` 中只有安装包、便携包、对应源码和 `checksums.txt`。核对源码和安装包均不包含个人数据。在 GitHub Actions 手动运行 Windows build and release，核对构建结果。
3. 核对 main 已推送，目标标签尚不存在。只推送匹配的标签，例如版本为 3.4.0 时使用 `git tag v3.4.0` 和 `git push origin refs/tags/v3.4.0`。不要移动已经发布的标签。失败时先检查工作流记录和草稿，修复源码请使用新版本。
4. 在 Releases 核对标签提交、四个附件、私有或公开状态。用全新目录复验便携包，以及先取消再重新下载、哈希不符、升级失败恢复等路径。安装版覆盖升级须在独立 Windows 测试用户中验证。

## 更新信任范围

Rust 负责稳定版本比较、选择附件、用户确认和进程交接。Windows PowerShell 脚本在编译时嵌入，负责通过 HTTPS 下载、复核、安装和备份恢复。版本源固定为 `Daaduo/NekoWatch`。分叉发行前应替换更新源、认证账号及说明，并核对程序标识、单实例互斥量和数据目录，避免与原版相互影响。

检查只接受正式发布、完整匹配版本的 Windows x64 文件和 GitHub 提供的 SHA-256。私有访问需主动勾选。下载跳转仅限 GitHub 附件域名，不转发凭据。校验值和文件来自同一发布方，不能防御发布账号失陷。维护者应保护账号、工作流和版本标签。当前没有独立的发布签名或 Windows 代码签名。
