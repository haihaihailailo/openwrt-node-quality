# openwrt-node-quality (`luci-app-node-quality`)

面向 OpenWrt 和 OpenClash (Mihomo) 的节点质量插件。按订阅优选出口，在 IP 纯净度、延迟、实测速度的基础上考虑历史成功率和延迟抖动。使用 LuCI 查看结果，无常驻进程。

## 核心特性

- **零常驻内存**：无后台守护进程，通过 OpenWrt `rpcd` 按需触发，定时由系统 `cron` 调度。
- **纯 Rust 静态编译（`aarch64-unknown-linux-musl`）**：零系统库依赖，内置纯 Rust `rustls` TLS 1.3，不依赖路由器旧版 OpenSSL，兼容 OpenWrt 21.02 与 OpenWrt 24/25。
- **多槽隔离并发探测**：对当前激活订阅自动注入 4 路仅回环 `127.0.0.1:17896..17899` 隔离探测入站与隐藏选择组，绝不干扰日常上网策略组。
- **多订阅切换与隔离沙盒检测（v1.2.0+）**：自动发现 `/etc/openclash/config/` 下的全部订阅配置，在 LuCI 看板自由切换查看与检测任意订阅。检测**非当前激活订阅**时自动启动仅回环临时隔离沙盒 Mihomo（动态回环端口、继承主 OpenClash 绕过 GID 防止透明代理套娃、0 规则集、测完自动清理进程与临时目录），**全屋零断网、零常驻进程**。支持单订阅检测与一键「检测全部」，未归组的节点在「其他」中展示。
- **地区 / AI 独立多策略 + 场景预设（v1.5.0+）**：在 LuCI 设置页将**普通地区自动组**与**AI 自动组**清晰分区，并提供「日常均衡」「极致速度」「原生低延迟」「严格纯净」一键场景预设，无需改代码即可按需切换：
  - **普通地区自动组（4 档）**：综合评分固定顺位（默认 `weighted_fallback`）、低延迟优先（`latency_first`）、均衡降档（`balanced`）、严格纯净度优先（`purity_first`）。
  - **AI 自动组（3 档）** 支持纯净优先、低速或不稳定时让位（默认 `purity_balanced`）、严格纯净度优先（`purity_strict`）和综合评分（`weighted`）。
- **8 档统一纯净度模型 + 决赛圈串行限流测速（v1.4.0+）**：完整支持 6 源出口/质量判定（`ipLocate`、`ipApiIs`、`proxyCheck`、`ipQuery`、`ip-api.com`、多源出口 IP），按 `T1`（住宅纯净）→ `T2`（商宽/移动）→ `T3`（机房干净）→ `T4a/T4b/T4c` → `T5` → `T6` 分层，带 72h IP 共享缓存与 24h 速度缓存。巡检决赛圈采用**单槽串行独占带宽 + 节点内多线程流**（默认 2 线程、`3s / 25 MB` 封顶、零落盘）避免多节点并发互相抢宽带，按可配权重（默认纯净度 25 / 延迟 35 / 速度 40）计算三维综合分。
- **按需多线程单节点 / 当前出口测速（v1.4.1+）**：支持在 LuCI 顶栏一键测试当前「节点选择」或任意策略组实际落地的出口节点，或在节点明细表对单个节点直接测速；全程走独立回环探测槽多线程并发流式限流（默认 4 线程、`5s / 200 MB` 封顶），充分跑满高带宽节点且不干扰日常上网，结果实时写入速度缓存与看板。
- **原生 LuCI 界面**：挂载在 **服务 → 节点质量**，复用路由器管理员登录认证，支持订阅切换、8 档质量与综合分看板、当前出口/单节点一键测速、多条件筛选搜索、单订阅/全订阅检测与强制刷新、实时阶段与沙盒进度、权重与测速参数设置、运行日志与 **GitHub Releases 在线检查更新 / SHA-256 校验一键更新**。

## 稳定性评分（1.6.0）

- 沿用已有巡检与 Mihomo 回环控制器的 `extra` 探测记录。按订阅和节点名区分线路，普通 204 与 OpenAI 各保留最近 16 条、最长 14 天。同一目标相邻不超过 10 秒的重试合并为最后一次结果，重读同批历史不增加样本。明确失败或超时计入失败，缺测跳过。不同地址间、失败前后不比较延迟。同名线路在同一订阅内被换成另一条线路时，旧样本会随窗口滚动淘汰。
- 成功率为成功次数除以有效探测次数。抖动为同一目标相邻成功延迟差的绝对值均值，至少两对才计入。扣分由失败率乘 35 和相对抖动乘 15 组成。相对抖动先扣除 5 ms 容差，再除以样本对平均延迟（最低按 100 ms），最大按 1 计。少于 3 次不扣分，3 至 7 次按次数除以 8 缩放，从第 8 次起按全额计算。
- 综合分、测速候选和旧首选保护都使用稳定性。旧首选扣分比领先者多出设定的防震荡分差时，取消优先保留。AI 均衡模式扣分达 10 或 20 分时最多降一档或两档，与低速降档取较大值，干净的 T1–T3 最低到 T3。严格纯净模式只在同档比较。未测到任何 AI 延迟的组沿用常规结果。普通地区的原生低延迟模式仍由 Mihomo 实时优选。
- 按「地区节点」「地区-自动」「地区-AI-自动」配对。现网读取 Mihomo 已解析的成员，普通和 AI 分别选候选。仅当整组都符合 AI 检测范围时才批量探测，否则只探测允许的节点并限制并发。没有声明分组的原始订阅仍沿用名称识别。
- 离线沙盒和写回步骤共同核对当前成员。支持显式列表、静态节点的 `include-all`、`include-all-proxies`、`filter` 与 `exclude-filter`。表达式最多 8 KiB、16 个分段，限制编译开销和回溯次数。遇到无法求值的表达式、外部提供者或 `exclude-type` 等无法可靠还原的条件时，保留原组。
- 旧报告不能把已排除的成员重新加入组。显式列表中未测速的新成员按原顺序保留在末尾。再次处理已分层配置时先从配置本身展开工具生成的隐藏组，缺失报告时仍保留节点和主备关系。手选组保持不变。
- 历史和顺位一起原子保存到 `/etc/openclash/node-quality/orders/<订阅>.json`，只保留本轮节点。单份新报告超过 4 MiB 或有效率低于保护阈值时保留原报告。旧版报告可直接读取。LuCI 的常规延迟和 OpenAI 延迟两栏分别显示成功率、样本数和抖动。
- **自动发版**：推送 `v*` 标签后由 GitHub Actions 自动测试、交叉编译并发布 `.ipk` 与 `SHA256SUMS.txt` 至 Releases。

## 常用命令行（OpenWrt）

```sh
# 列出已发现的全部 OpenClash 订阅
node-quality profiles

# 检测当前激活订阅（现网热通道）
node-quality run

# 使用隔离沙盒检测指定订阅（不切换不重启主 OpenClash）
node-quality run --profile <订阅名>

# 依次检测全部订阅（非当前订阅自动走隔离沙盒）
node-quality run --all

# 手动测试当前「节点选择」落地出口的实时下载速度（隔离探测槽执行）
node-quality speedtest --group "节点选择"

# 手动测试指定节点的实时下载速度（可选 --secs 5 --mb 200 --threads 4）
node-quality speedtest --node "<节点名>" --secs 5 --mb 200 --threads 4

# 检查/应用 GitHub Releases 在线更新
node-quality update --check
node-quality update --apply
```

## 本地测试与构建

```powershell
# 运行单元测试
cargo test --locked

# 校验 LuCI 前端 JS 语法
node --check openwrt/www/luci-static/resources/view/node-quality/index.js

# 交叉编译 ARM64 musl Release 二进制
cargo build --release --locked --target aarch64-unknown-linux-musl

# 打包标准 OpenWrt .ipk 安装包
python tools/build_ipk.py
```

## 安装与卸载（OpenWrt）

安装或升级前使用同一发布页的 `SHA256SUMS.txt` 核对安装包。

```sh
opkg install /tmp/luci-app-node-quality_1.6.0-1_aarch64_cortex-a53.ipk
```

卸载时执行 `opkg remove luci-app-node-quality`。
