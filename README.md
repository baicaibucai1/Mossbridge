# Mossbridge

> 通向朋友的小世界

面向私人 Java 版 Minecraft 服务器的 Windows 启动器。

## 当前状态

- 阶段：S1 原版启动已验证，Tauri 2 安装版 UI 已可运行
- 平台：Windows 10/11 x64（V1）
- 技术路线：Tauri 2 + Rust Core + React/TypeScript
- 首个启动目标：Minecraft 1.21.1（Java 21）
- 产品性质：非盈利、朋友私服使用
- 当前能力：一体式无边框窗口、服务器状态、Java 21 检测、客户端检查/安装、Modrinth `.mrpack` 识别、启动后直接进入服务器、启动状态与日志事件、离线用户名启动
- 安装包：`target/release/bundle/nsis/Mossbridge_0.1.0_x64-setup.exe`
- 最后更新：2026-12-09

## 产品原则

启动器只做“私服客户端发行器”：让朋友稳定地拿到同一套客户端、连同一个服，而不是做通用启动器。

## 文档

- [Mossbridge 架构与 V1 范围](docs/architecture.md)
- [Spike 计划](docs/spike-plan.md)
- [测试服务器访问与运维](docs/test-server.md)
- [白底图标](docs/icon-concepts/mossbridge-icon-white.svg)
- [黑底图标](docs/icon-concepts/mossbridge-icon-black.svg)

## 图标

白底与黑底版本共用同一套立方体轮廓，仅调整背景和表面渐变。Windows 可执行文件、安装包与界面统一使用白底版本；黑底版本作为深色场景备用资产保留。

## 安装版

```powershell
Start-Process 'target\release\bundle\nsis\Mossbridge_0.1.0_x64-setup.exe'
```

默认安装到当前用户目录 `%LOCALAPPDATA%\Mossbridge`。游戏数据位于 `%APPDATA%\Mossbridge\minecraft`，日志位于 `%LOCALAPPDATA%\com.mossbridge.launcher\logs`。

首次以 Mossbridge 启动时，如果新数据目录不存在且旧目录 `%APPDATA%\MCLauncher\minecraft` 存在，启动器会尝试将旧目录原子迁移到新位置；迁移失败时继续使用旧目录，保证已有客户端仍可启动。

启动器会按以下顺序查找 Java 21：`MOSSBRIDGE_JAVA`（兼容 `MC_LAUNCHER_JAVA`）、`JAVA_HOME`、`PATH`、数据目录下的 `runtime`/`java`/`.runtime`。当前版本尚未自动下载 Java；本机开发环境可使用 `.tools` 中的 Temurin JRE 21。

## 开发与构建

```powershell
pnpm install
pnpm tauri dev
pnpm tauri build
```

如果 Tauri 下载 NSIS 超时，但本机已有 NSIS 缓存，可先设置：

```powershell
$env:NSIS_PATH = "$env:LOCALAPPDATA\tauri\NSIS"
pnpm tauri build
```

CLI 仍可用于独立验证 Core：

```powershell
cargo build --workspace --offline
target\debug\launcher-cli.exe doctor
target\debug\launcher-cli.exe launch --version 1.21.1 --root .minecraft-test --username Dev --memory 2048 --server mcp16.rhymc.com:1083
target\debug\launcher-cli.exe pack inspect <file.mrpack>
```

首次启动会下载版本 JSON、client jar、libraries、assets 和 natives。当前使用离线用户名，不代表微软登录已经完成。

启动 1.21.1 时使用 Minecraft 的 `--quickPlayMultiplayer` 参数直接连接服务器，不进入单人游戏主界面。

整合包识别目前支持 Modrinth `.mrpack`，会读取 `modrinth.index.json`，解析 Minecraft/加载器版本、文件哈希、下载源、`env` 标记与 `overrides`，并拒绝路径穿越、重复路径、符号链接和 Windows 保留设备名。识别阶段不会解压或执行包内文件。

测试或迁移时可以用 `MOSSBRIDGE_HOME`（兼容 `MC_LAUNCHER_HOME`）覆盖游戏数据根目录。

HTTP 客户端默认直连 Mojang；如果环境需要代理，可设置 `MOSSBRIDGE_PROXY`（兼容 `MC_LAUNCHER_PROXY`），例如：

```powershell
$env:MOSSBRIDGE_PROXY = "http://127.0.0.1:7890"
```

## 下一步

按 `docs/spike-plan.md` 继续完成 Java 自动安装、整合包安装/校验、CurseForge 与完全 zip 识别、微软登录和整合包导出。
