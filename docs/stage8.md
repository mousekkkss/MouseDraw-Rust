# 第八阶段工作台、精修和辅助工具

在 Windows 和 Android 原生界面接入图像生成、离线精修和可选的平板工具。进度按功能和证据记录。四种 MouseDraw 布局仍是主要入口。

## 按操作查找

| 要做的事 | 入口与说明 |
|---|---|
| 在现有工程旁边打开生成面板 | 工具与窗口中的 NovelAI 面板，见[生成和结果回贴](generation.md) |
| 建立画板、框选精修区域、比较和混合候选 | 工具与窗口中的精修框，见[精修文件和合成](refine.md) |
| 放大画稿、处理透明背景及边缘 | 精修工作台的高清工具，见[细节](detail.md)、[缩放](scaling.md) |
| 连接本地服务、选择工作流、模型、LoRA | [Rat Image AI](rat.md) |
| 查询账户、会话使用、加密存储和清除 | [设备凭据](vault.md) |
| 启用辅助工具、原位拖控制点和使用浮动面板 | [平板与轻绘工具](creative.md)，包括参考线、形状、选区、变换、液化、图案、文字、滤镜、曲线和焦点 |
| 查看画笔、切层和协作延迟 | [可选的本机诊断](diagnostics.md) |

## 云端检查

| 检查 | 验证内容 |
|---|---|
| [原生凭据](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52660928431)、[数据隔离](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52660927022) | 合成账户、系统保护调用、导入/恢复中排除凭据。Android 平台使用密钥库的实际生命周期仍待设备验证 |
| [候选 GPU 合成](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52661987112)、[服务环回](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52662648023)、[缩放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52663292389) | 分辨率、精度、蒙版和渐变、异常响应、取消与重试边界 |
| [生成与候选](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52664155895)、[辅助与协作](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52664723669) | 模拟图片服务、费用核对、延迟回复、并发修改、配对电脑与精修数据通道 |
| [轨迹投影](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52666239587)、[笔与手指](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52668271971) | 高低位深排线、离笔断开、压力、轴向与径向选择、辅助开关和撤销 |
| [原位编辑与选区](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52671007254)、[图案、液化与填充](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52671899138) | 多种窄屏和横屏合成输入，选区加减与蒙版、对照和多模式编辑 |
| [stage-8a-generation](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-8a-generation) | [工作台与离线模拟](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52673797003) 1,455 次测试通过、160 张合成画面。[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52674281817)通过 |
| [服务复核](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52675249887)、[诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52677179605) | 第二轮检查 1,484 次测试通过，另有[启用诊断的双端构建检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52677263202)。诊断默认关闭 |
| [曲线与焦点](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52676131343)、[平板交互](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52677996855) | 可编辑效果、共享焦点蒙版，桌面、平板和窄屏的针对性检查 529 次通过，167 张合成画面 |

### 双端试用包

[stage-8b-tablet](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-8b-tablet) 的[原生构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52678491810)使用提交 33ef37f，含平板辅助、曲线与焦点、可选的本机逐笔诊断。两份产物均供隔离试用。下载需要登录，产物保留约五天。后续画笔性能和桌面浮窗修改见[验收记录](acceptance.md)。

- [Windows x64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52678491810/artifacts/18210899995) 包含可执行程序、便携压缩包和安装程序。未使用正式签名。
- [Android ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52678491810/artifacts/18211915596) 的包名为 `studio.mousedraw.rust.preview`，使用临时签名。不同预览构建间可能无法覆盖。请单独保存需要保留的试用文件。

每次检查运行的范围不同，表中数字不能相加作为覆盖率。软件 Vulkan 负责合成输入和离屏画面。界面预览用程序生成的简单色块、线条和图层，原始录屏、实际设备图像和个人数据留在设备上。

## 待验收

- 使用用户授权的测试环境核实实际服务目录、模型版本、账户权限、计费、输出质量和真实网络断线恢复。迄今只用了模拟接口和受控环回。
- 比较桌面、平板、悬浮和轻绘布局在目标设备的点击范围、文字度量、按压时序、笔与触控竞争、撤销及连续拖动响应。
- 用设备上的实际工程副本和笔刷做导入、回写、长期编辑与压力检查。真实手感、触控延迟、帧率、峰值占用和热稳定性待实机验收。
- 保留稳定版和原签名。未放行正式构建、发布或覆盖更新。
