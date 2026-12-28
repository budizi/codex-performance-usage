# codex-performance-usage

**Codex-Performance & usage** 是一个默认使用简体中文的 Codex 桌面端性能与用量底栏。受 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) 的「性能与用量」启发，把会话统计、Token 用量和上下文占用放在 Codex 输入框旁。当前版本提供简体中文界面，无需安装 DeepSeek Harness。

## 下载与运行

打开 [GitHub Releases](https://github.com/budizi/codex-performance-usage/releases/latest)，在 Assets 选择 Windows x64 的 ZIP。

| 下载包 | 适合 |
| --- | --- |
| `codex-performance-usage-1.0.0-win-x64.zip` | **推荐。** 内含所需的 .NET 运行时，解压即可运行。 |
| `codex-performance-usage-1.0.0-win-x64-lite.zip` | 已安装 [.NET 10 Desktop Runtime（Windows x64）](https://dotnet.microsoft.com/zh-cn/download/dotnet/10.0)，希望下载更小的文件。 |

1. 将整个 ZIP 解压到一个可写的本地文件夹。
2. 打开 Codex 桌面端的本地聊天，双击解压目录内的 **CodexPerformanceUsage.exe**。
3. 找不到底栏时，在程序目录运行 `./CodexPerformanceUsage.exe --welcome` 打开设置。右键底栏可设置主题、随 Codex 启动和退出。

当前验证环境为 **Windows 11 x64、Microsoft Store 版 Codex 桌面端**。底栏依赖 Codex 的窗口布局和本机会话记录。宿主更新后，定位与数据兼容性可能需要调整。

## 三段底栏

| 单击 | 详情 |
| --- | --- |
| 速度表 | 会话轮数、请求步数、输出速度、模型档位、等待与工具耗时、平均首 Token 延迟 |
| 圆柱 | 累计 Token、输入与缓存分项、输出、本聊周额度消耗估算 |
| 圆环 | 上下文窗口占用、剩余量、估算分类、压缩次数 |

再次单击、点击外部或切换会话可关闭详情。按住底栏约 0.2 秒后可水平拖动，松手保存位置。空间不足时底栏会缩为图标，失焦或最小化时会隐藏。明暗主题默认跟随 Windows。

「随 Codex 启动」默认为关闭。开启后，当前 Windows 用户的计划任务会在兼容的商店版 Codex 启动时运行底栏，主窗口关闭后退出。移动文件夹或卸载前可关闭该设置。

## 数据与估算

- 程序在本机只读 Codex 日志、SQLite 会话索引和会话文件。实时估速通过 Windows 辅助功能读取正在生成的可见回复，可在设置中关闭。无需额外的 API 密钥。
- 周耗是本聊天对整周额度的估算。程序用本机其他会话的额度跳点校准比例，其他聊天的消耗不会计入当前聊天。缺少样本或有效快照时显示「—」。跨设备、共享额度或缺失记录都会影响估算。
- 上下文类别基于本机日志分词。报告中的「≈」表示估算，记录缺少数据时会显示「—」。

## 构建与来源

使用 PowerShell 7.2+ 和 .NET 10 SDK。发布目录须为空，`-SelfContained` 会把运行时随程序打包。

```powershell
./build.ps1 -Destination ./publish/win-x64 -SelfContained
./build.ps1 -Destination ./publish/win-x64-lite
```

本项目从 [Codex Pulse v0.3.10](https://github.com/asthefool/codex-pulse/tree/1ff9ab13b9f0e4c03c10aff41019e4127ab0fd8d) 的 Windows 应用改造而来，沿用其部分会话采集、日志解析、窗口挂载和 WPF 代码，保留 [MIT 许可和版权声明](LICENSE)。三段底栏的读数组织与交互受 DeepSeek Harness 启发，由本项目实现，未引入 DSH 源码或资源。这是第三方项目。

o200k_base 词表保留 [上游许可](https://github.com/budizi/codex-performance-usage/blob/main/src/CodexPulse/tiktoken-LICENSE.txt)。自包含发布包另附 .NET 运行时许可。

[浅色校样](https://github.com/budizi/codex-performance-usage/blob/main/proof/light-100.png) · [深色校样](https://github.com/budizi/codex-performance-usage/blob/main/proof/dark-125.png)
