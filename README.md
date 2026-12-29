<p align="center">
  <img src="native/assets/Pulse.svg" width="88" height="88" alt="指令鲸应用图标">
</p>
<h1 align="center">Codex Performance &amp; Usage</h1>
<p align="center"><strong>Codex的DSH底部性能与用量状态栏</strong></p>
<p align="center">界面移植自 <a href="https://github.com/deepseek-ai/deepseek-harness">DeepSeek Harness</a> 底部状态栏，让 Codex 看着也很舒服。</p>
<p align="center">
  <strong><a href="https://github.com/budizi/codex-performance-usage/releases/download/v2.0.3/codex-performance-usage-2.0.3-win-x64.zip">下载 v2.0.3 便携 ZIP · Windows x64 · 559 KiB</a></strong>
  · <a href="https://github.com/budizi/codex-performance-usage/releases/tag/v2.0.3">更新说明与校验文件</a>
  · <a href="native/README.zh.md">使用与移除</a>
</p>
<p align="center"><strong>打开 ZIP，只需把 <code>CodexPerformanceUsage.exe</code> 拖到固定文件夹，双击即可使用。</strong><br>主程序仅 646 KiB，无需安装，无需解压其他文件。</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="proof/v2-dark.png">
    <img src="proof/v2-light.png" width="960" alt="透明底栏及会话统计、用量与额度、上下文三张详情卡，使用演示数据">
  </picture>
</p>

<p align="center"><a href="proof/v2-light.png">浅色截图</a> · <a href="proof/v2-dark.png">深色截图</a> · 图中并列展示三张详情卡，实际每次展开一张</p>

在 Codex 输入框旁查看回复速度、Token 用量、缓存命中率和上下文占用。底栏使用 Rust 和 Windows 原生窗口重新绘制，无需安装 .NET。切到其他应用时自动隐藏，空间不足时先精简为图标。

**v2.0.3 修复了「本聊周耗估算」一直显示「—」、账号周用量停在旧值的问题。** 当日志中的周重置时间短暂偏移时，底栏会结合前后记录和已用比例判断周期，继续计入同一周的聊天用量。

## 开始使用

适用于 **Windows 11 x64** 上的 Microsoft Store 版 Codex 本地聊天。

1. 打开 Codex，进入有用量记录的本地聊天。
2. 打开下载的 ZIP，把 `CodexPerformanceUsage.exe` 拖到固定文件夹，例如 `E:\Apps\CodexPerformanceUsage`。
3. 双击拖出的 EXE，切回 Codex，底栏就会出现在输入框旁。

**从 v2.0.2 升级**　右键底栏选择「退出底栏」，用新版 EXE 替换原文件，再双击启动。保留原目录下的 `quota-v2`，程序会自动重新计算，无需清缓存或重启 Codex。

| v2.0.3 文件大小 | 体积 |
| --- | ---: |
| ZIP 下载包 | 约 559 KiB |
| 仅拖出主程序即可运行 | **646 KiB** |
| 完整解压，含主程序、说明与许可 | 约 3.13 MiB |

以上均不含运行时生成的额度缓存。分享时请保留完整 ZIP。

**能直接在压缩包里双击吗？** 部分压缩工具会先提取临时副本再启动。检测到程序位于系统临时目录时，底栏仅供临时使用，不会登记随启，额度校准也只在内存中进行。长期使用请先拖出 EXE。

在固定目录首次运行默认开启「随 Codex 启动」，可在右键菜单取消。额度缓存保存在 EXE 旁的 `quota-v2` 文件夹，建议另留 8 MiB，按需写入，不预占空间。目录不可写时仅在内存中计算。

单击底栏任意一段展开详情，再点一次收起。找不到底栏时，再次双击程序可查看原因和处理建议。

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

源码位于 [native](native/)。在 Windows x64 上安装 Rust stable 和 PowerShell 7 后，在仓库根目录运行 `./native/package.ps1`。脚本运行测试、构建正式程序并生成便携 ZIP 和 SHA-256 校验文件。

本项目采用 [MIT 许可](LICENSE)。分发时请保留[第三方声明](native/THIRD-PARTY.txt)和包内 Rust 许可。
