<p align="center">
  <img src="src/CodexPulse/Pulse.svg" width="88" height="88" alt="指令鲸应用图标">
</p>
<h1 align="center">Codex Performance &amp; Usage</h1>
<p align="center">在 Codex 输入框旁，随时查看回复速度、Token 用量、缓存命中率和上下文占用。</p>
<p align="center">
  <strong><a href="https://github.com/budizi/codex-performance-usage/releases/download/v2.0.0/codex-performance-usage-2.0.0-win-x64.zip">下载 v2.0.0 · Windows x64</a></strong>
  · <a href="https://github.com/budizi/codex-performance-usage/releases/tag/v2.0.0">更新说明与校验文件</a>
  · <a href="native/README.zh.md">使用与卸载</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="proof/v2-dark.png">
    <img src="proof/v2-light.png" width="960" alt="透明底栏及会话统计、用量与额度、上下文三张详情卡，使用演示数据">
  </picture>
</p>

<p align="center"><a href="proof/v2-light.png">浅色截图</a> · <a href="proof/v2-dark.png">深色截图</a> · 图中并列展示三张详情卡，实际每次展开一张</p>

这是为 Microsoft Store 版 Codex 本地聊天制作的第三方 Windows 工具，界面受 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) 启发。v2 使用 Rust 和 Windows 原生窗口，解压即可运行，无需安装 .NET。底栏跟随 Codex 窗口，切到其他应用时自动隐藏，空间不足时先精简为图标。

## 开始使用

1. 在 **Windows 11 x64** 上将 [ZIP](https://github.com/budizi/codex-performance-usage/releases/download/v2.0.0/codex-performance-usage-2.0.0-win-x64.zip) 完整解压到固定目录。
2. 打开 Codex，进入有用量记录的本地聊天，双击 `CodexPerformanceUsage.exe`，再切回 Codex。
3. 左键单击底栏任意一段查看详情，再点一次收起。右键可切换「随 Codex 启动」或退出底栏。

首次手动运行会为当前用户创建 Windows 计划任务，默认开启随启。取消勾选后会记住选择。「退出底栏」只结束本次运行。找不到底栏时，再次双击程序可查看原因和处理建议。

**从 1.x 升级**　先在旧版右键菜单或设置中关闭随启，退出旧版，再解压运行 v2。旧版设置不会自动迁移。[查看 1.x 说明](README-v1.md)

## 三段底栏

| 位置 | 平时显示 | 点击展开 |
| --- | --- | --- |
| 左侧 · 会话统计 | 轮次、步数、回复速度 | 模型、首 Token 延迟、压缩次数和会话状态 |
| 中间 · 用量与额度 | 累计 Token、缓存命中率 | 输入与输出明细、本聊周耗估算、账号周额度和 5 小时额度 |
| 右侧 · 上下文 | 当前占用比例和圆环 | 最近请求的用量分布、容量与剩余空间 |

**缓存命中率**按本聊缓存读取量占总输入量的比例计算。缓存已计入输入，不会重复相加。**本聊周耗**根据本机记录和账号额度变化估算，可能受其他设备用量影响。额度重置后按新周期计算，样本不足时显示「—」。

**上下文占用**取自最近一次有效请求和日志记录的窗口容量。Codex 可能提前压缩。压缩完成后，底栏等待下一次有效请求更新占比，聊天累计 Token 继续保留。

## 本地数据与兼容性

程序只读访问本机 Codex 日志、会话索引和用量记录。生成过程中会通过 Windows 辅助功能读取可见回复的增长来估算速度。程序不上传数据，不保存聊天正文。额度校准会在本机缓存数值摘要，详见[数据与诊断](native/README.zh.md#数据与诊断)。

深浅色跟随 Windows 应用主题。若 Codex 单独使用相反主题，文字对比度可能降低。Codex 的窗口布局或日志格式变化也可能影响定位和读数。

## 构建与许可

使用 Windows x64、Rust stable 和 PowerShell 7，在仓库根目录运行 `./native/package.ps1`。脚本运行测试、构建正式程序并生成 ZIP 和 SHA-256 校验文件。v2 源码位于 [native](native/)，旧版 .NET 构建脚本仅用于 1.x。

项目源自 [Codex Pulse](https://github.com/asthefool/codex-pulse)，保留原版权声明与 [MIT 许可](LICENSE)。分发时请保留[第三方声明](native/THIRD-PARTY.txt)和包内 Rust 许可。
