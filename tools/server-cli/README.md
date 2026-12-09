# Mossbridge Server CLI

Mossbridge 项目的正式服务端组件。它把一份客户端文件目录转换成可校验的更新清单，并通过只读 HTTP 服务提供给启动器。

服务端和客户端共享 [`mossbridge-protocol`](../../crates/mossbridge-protocol/src/lib.rs) 中的清单数据结构、路径规则和 URL 校验。Linux 发布产物是静态 musl 单文件，不依赖 Python、JVM 或其他运行时。

完整协议见 [`docs/server-sync.md`](../../docs/server-sync.md)。

## 构建

Windows 或本机调试：

```powershell
cargo build -p mossbridge-server --release
```

Linux 静态二进制：

```bash
rustup target add x86_64-unknown-linux-musl
RUSTFLAGS="-C linker=$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld -C link-self-contained=yes" \
cargo build -p mossbridge-server --release --target x86_64-unknown-linux-musl
```

产物：

```text
target/x86_64-unknown-linux-musl/release/mossbridge-server
```

可以把二进制复制到任意相同架构的 Linux 服务器。`file` 应显示 `statically linked`。

上面的命令使用 Rust 工具链自带的 `rust-lld` 和 self-contained 链接，不需要额外安装 `musl-gcc`。如果目标机已经准备了 musl 交叉工具链，也可以把 `linker` 换成 `musl-gcc`。

## 生成清单

```powershell
target\release\mossbridge-server.exe build `
  --root D:\MossbridgeClient `
  --out D:\MossbridgeUpdate `
  --name "Rhyme MC" `
  --pack-version 1.5.1 `
  --minecraft 1.21.1 `
  --loader-kind neoforge `
  --loader-version 21.1.268 `
  --server mcp16.rhymc.com:1083
```

输出目录结构：

```text
MossbridgeUpdate/
  manifest.json
  files/
    <sha256>/
      mods/...
      config/...
```

`build` 会：

- 计算每个文件的 SHA-256 和大小。
- 生成稳定的 `revision`，客户端可据此判断是否有更新。
- 默认排除存档、日志、截图、崩溃报告和用户选项等本地文件。
- 拒绝符号链接、路径穿越、Windows 保留文件名、大小写冲突以及文件/目录同名。
- 校验服务器地址、加载器类型、外部 URL 和公告字段。
- 使用内容寻址文件路径，并最后原子替换 `manifest.json`。
- 对已存在且哈希正确的内容文件直接复用，损坏时自动修复。

需要排除其他文件时可重复传入 `--exclude`：

```powershell
target\release\mossbridge-server.exe build ... --exclude "*.bak" --exclude "config/private/*"
```

## 外部下载链接

文件可以托管在对象存储或其他下载服务器。传入一个路径到 URL 的 JSON 映射：

```json
{
  "mods/example.jar": "https://cdn.example.com/mods/example.jar",
  "resourcepacks/example.zip": "https://cdn.example.com/packs/example.zip"
}
```

```powershell
target\release\mossbridge-server.exe build ... --links D:\links.json
```

被映射的文件仍参与 SHA-256 校验，但不会复制到清单服务器的输出目录。客户端会把相对 `url` 解析为相对清单地址的路径；绝对 URL 则直接作为下载源。

## 检查清单

```powershell
target\release\mossbridge-server.exe inspect --root D:\MossbridgeUpdate
target\release\mossbridge-server.exe inspect --root D:\MossbridgeUpdate --json
```

## 启动服务

```powershell
target\release\mossbridge-server.exe serve `
  --root D:\MossbridgeUpdate `
  --bind 0.0.0.0 `
  --port 35384
```

服务端口必须是 **Minecraft 游戏端口 + 1**，否则客户端无法自动发现：

```text
https://<server>:<game-port + 1>/manifest.json
```

例如游戏地址是 `mc3.rhymc.com:35383`，发布服务就应监听 `35384`。也可以把清单反向代理到 `https://<server>/.well-known/mossbridge.json`。

健康检查：

```text
http://<server>:35384/healthz
```

服务只允许读取输出目录中的普通文件，目录列表关闭。清单使用 `no-cache`；内容寻址文件使用 `public, max-age=31536000, immutable`；404 和错误响应使用 `no-store`。

旧版本的内容寻址文件不会在每次构建时自动删除，可按需清理 `files/` 下不再被 `manifest.json` 引用的哈希目录。

`--server` 是必填项。`--name`、`--pack-version`、`--minecraft`、加载器版本和外部 URL 都有长度与字符校验；发布前失败会直接退出，不会留下半份输出目录。

默认服务是 HTTP，适合内网或临时联调。公网部署应在前面加 Nginx/Caddy HTTPS 反向代理；当前清单还没有签名。

## 测试

```powershell
cargo test -p mossbridge-protocol -p mossbridge-server
```

覆盖共享协议、路径冲突、URL 校验、构建、内容寻址、外部链接、篡改修复、HTTP 缓存头和目录列表关闭。

## Linux systemd

仓库内提供了收紧权限后的服务单元。先把静态二进制安装到 `/opt/mossbridge/mossbridge-server`：

```bash
install -m 755 mossbridge-server /opt/mossbridge/mossbridge-server
install -m 644 mossbridge-update.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now mossbridge-update.service
```

服务默认读取 `/opt/mossbridge/public`，监听 `35384`，并以无登录权限的 `mossbridge` 用户运行。若游戏端口不是 `35383`，需要同步修改 unit 中的 `--port`。
