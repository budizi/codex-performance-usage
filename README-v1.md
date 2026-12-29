# Codex Performance & Usage 1.x

> 这是旧版文档。[返回 v2 主页](README.md)

**Codex-Performance & usage** 是为喜欢 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) 底部「性能与用量」状态栏、也想在 Codex 里用上同款体验的人做的。

会话速度、Token 用量、本聊周耗估算和上下文占用都在输入框旁，平时扫一眼就能看到，想细看时点一下。读数就在手边，聊天也更顺手。界面默认使用简体中文。

## 下载与运行

打开 [GitHub Releases](https://github.com/budizi/codex-performance-usage/releases/tag/v1.0.1)，在 Assets 选择 Windows x64 的 ZIP。

| 下载包 | 适合 |
| --- | --- |
| `codex-performance-usage-1.0.1-win-x64.zip` | **推荐。** 内含所需的 .NET 运行时，解压即可运行。 |
| `codex-performance-usage-1.0.1-win-x64-lite.zip` | 已安装 [.NET 10 Desktop Runtime（Windows x64）](https://dotnet.microsoft.com/zh-cn/download/dotnet/10.0)，希望下载更小的文件。 |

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

首次手动运行时，程序会为当前 Windows 用户默认开启「随 Codex 启动」。之后打开兼容的 Microsoft Store 版 Codex，底栏会自动启动，Codex 主窗口关闭后退出。

在设置页或底栏右键菜单取消勾选即可关闭。程序会保留已有安装的选择。若 Windows 阻止注册任务，仍可手动运行。移动文件夹或卸载前，可先在原目录关闭随启。

## 数据与估算

- 程序在本机只读 Codex 日志、SQLite 会话索引和会话文件。实时估速通过 Windows 辅助功能读取正在生成的可见回复，可在设置中关闭。无需额外的 API 密钥。
- 周耗是本聊天对整周额度的估算。程序用本机其他会话的额度跳点校准比例，其他聊天的消耗不会计入当前聊天。缺少样本或有效快照时显示「—」。跨设备、共享额度或缺失记录都会影响估算。
- 上下文类别基于本机日志分词。报告中的「≈」表示估算，记录缺少数据时会显示「—」。

## 构建

使用 PowerShell 7.2+ 和 .NET 10 SDK。发布目录须为空，`-SelfContained` 会把运行时随程序打包。

```powershell
./build.ps1 -Destination ./publish/win-x64 -SelfContained
./build.ps1 -Destination ./publish/win-x64-lite
```

[浅色校样](https://github.com/budizi/codex-performance-usage/blob/main/proof/light-100.png) · [深色校样](https://github.com/budizi/codex-performance-usage/blob/main/proof/dark-125.png)

## 来源与许可

本项目基于 [Codex Pulse v0.3.10](https://github.com/asthefool/codex-pulse/tree/1ff9ab13b9f0e4c03c10aff41019e4127ab0fd8d) 的 Windows 应用改造，沿用其中的部分会话采集、日志解析、窗口挂载和 WPF 代码，并保留原版权声明和 [MIT 许可](LICENSE)。

三段底栏由本项目实现，DeepSeek Harness 提供了读数组织与交互的灵感。o200k_base 词表保留 [上游许可](https://github.com/budizi/codex-performance-usage/blob/main/src/CodexPulse/tiktoken-LICENSE.txt)。自包含发布包另附 .NET 运行时许可。
