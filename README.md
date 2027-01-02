# MouseDraw · Rust

面向 Windows x64 和 Android ARM64 的原生二维绘画工作台。当前开发版本为 **1.0.0-alpha.2.1**，目标稳定版为 **1.0.0**。稳定版 0.10.19 继续保留。在完成兼容性、性能与恢复验收前，请仅使用工程副本。

本轮开发中的[性能与资源分档测量](docs/alpha2-performance.md)、[工程打开和撤销记录](docs/alpha2-open-history.md)、[绘画和图层合成对照](docs/alpha2-interaction.md)、[彩色笔尖与大笔刷](docs/alpha2-brush-memory.md)、[第二轮验收](docs/alpha2-acceptance.md)均列出了测试环境与限制。

> **Android 预览版存档提示**
> 包括 `d312c33` 在内的早期预览版可能无法写入已有工程。测试时请使用副本，保留应用数据，优先另存到新文件并重新打开检查。此问题只涉及 Rust 预览版。`53c9143` 已包含文件锁及工程目录修复。[独立模拟器验证](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52715658144)在另一进程读回了全部三笔，实体平板待验。请勿为了换包卸载含有草稿的预览应用。

> **Windows 预览版退出提示**
> 早期预览版有保存后关窗仍驻留的情况。请使用包含 `601c060` 修复的版本。[两次进程退出和重开检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52762256282)验证了新路径。命令行打开的文件会导入到独立工程，后续修改写进副本。

> **在同一平板保留多个预览版**
> 手动构建时可勾选 [`side_by_side`](docs/release.md#预览渠道)。APK 文件名和应用包名带完整运行编号，桌面上以 MouseDraw R 加末五位区分。各预览独立保存工程。更换版本前请从原应用导出副本，安装后再通过图库导入。

## 如何查看进展

- [进度与实际验证](docs/progress.md) 按里程碑记录已落地的内容、证据和阻塞项。
- [新旧功能对照](docs/migration.md) 可按工作流程查找，还有 [469 项命令](docs/commands.tsv) 及 [190 项滤镜](docs/filters.tsv) 的逐项台账。
- [生成和精修工作台](docs/generation.md)、[平板辅助工具](docs/creative.md) 与[本机性能诊断](docs/diagnostics.md) 说明常用操作和限制。
- [性能基线](docs/performance.md) 区分历史回放、云端模拟、设备提交和屏幕显示。
- [绘画性能与自动调节](docs/painting-performance.md) 说明 4 GB 及以下设备的轻量模式、笔迹预览、大笔刷和图层缓存。[跨设备接画](docs/collaboration.md#跨设备接画) 支持在已配对的电脑和平板间传递当前视角及编辑目标。
- [工程格式](docs/formats.md)、[相机原稿与显影](docs/camera.md)、[CLIP 只读导入](docs/clip.md) 与 [Android 迁移](docs/android.md) 约定如何保留旧作品、草稿、附加数据和签名。
- [设计与验证](docs/architecture.md) 说明输入、显示与持久化的边界。
- [预览包与正式发布](docs/release.md) 和[更新与回退](docs/update.md) 分别说明独立试用、签名验证和保留数据的要求。

本仓库只提供新编写的程序、构建配置及匿名化文档。笔刷归档、预设数据、贴图、字体、个人作品、截图、设备配置与签名密钥均不随仓库分发。云端用程序生成的合成用例。切勿把私有样本作为问题附件或测试资源提交。

[GitHub Actions](../../actions) 使用标准托管运行器。没有经过正式发布验收的构建均为开发版本，独立安装，无自动覆盖。
