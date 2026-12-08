# openwrt-node-quality (`luci-app-node-quality`)

面向 OpenWrt + OpenClash (Mihomo) 的轻量原生节点纯净度动态优选软件。

## 核心特性

- **零常驻内存**：无后台守护进程，通过 OpenWrt `rpcd` 按需触发，定时由系统 `cron` 调度。
- **纯 Rust 静态编译（`aarch64-unknown-linux-musl`）**：零系统库依赖，内置纯 Rust `rustls` TLS 1.3，不依赖路由器旧版 OpenSSL，兼容 OpenWrt 21.02 与 OpenWrt 24/25。
- **多槽隔离并发探测**：自动注入 4 路仅回环 `127.0.0.1:17896..17899` 隔离探测入站与隐藏选择组，绝不干扰日常上网策略组。
- **8 档统一纯净度模型**：完整支持 6 源出口/质量判定（`ipLocate`、`ipApiIs`、`proxyCheck`、`ipQuery`、`ip-api.com`、多源出口 IP），按 `T1`（住宅纯净）→ `T2`（商宽/移动）→ `T3`（机房干净）→ `T4a/T4b/T4c` → `T5` → `T6` 分层，带高延迟降档、72h IP 共享缓存、AI 最高档粘性防飘 IP 与防震荡零重启指纹。
- **原生 LuCI 界面**：挂载在 **服务 → 节点质量**，复用路由器管理员登录认证，支持 8 档质量看板、多条件筛选搜索、一键检测/强制刷新、实时阶段进度、参数设置、运行日志与 **GitHub Releases 在线检查更新 / SHA-256 校验一键更新**。
- **自动发版**：推送 `v*` 标签后由 GitHub Actions 自动测试、交叉编译并发布 `.ipk` 与 `SHA256SUMS.txt` 至 Releases。

## 本地测试与构建

```powershell
# 运行单元测试
cargo test

# 校验 LuCI 前端 JS 语法
node --check openwrt/www/luci-static/resources/view/node-quality/index.js

# 交叉编译 ARM64 musl Release 二进制
cargo build --release --target aarch64-unknown-linux-musl

# 打包标准 OpenWrt .ipk 安装包
python tools/build_ipk.py
```

## 安装与卸载（OpenWrt）

```sh
opkg install /tmp/luci-app-node-quality_1.0.0-1_aarch64_cortex-a53.ipk
opkg remove luci-app-node-quality
```
