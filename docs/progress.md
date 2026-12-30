# 开发与验证记录

目标 1.0.0。每一阶段保留可回退提交。已编写、云端测试、真机验收与正式发布分开记录。受设备、签名或授权限制的项目保持待办，独立工作可以继续。

[笔触、素材与持久化专项验证](brush-latency.md)列出合成输入、性能对照和仍需实机核对的范围。

|阶段|状态|证据或下一步|
|---|---|---|
|0 旧版与架构|已核对主要模块、注册项、历史报告，[云端检查通过](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52556056156)|[功能](migration.md) · [基线](performance.md) · [格式](formats.md) · [Android](android.md) · [设计](architecture.md)|
|1 原生绘画原型|双端云端构建通过，真机待验|[共享核心与 Vulkan 读回](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52558440384) · [Windows](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52558443189/job/162619047612) · [Android 重试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52558810399)|
|2 专业笔迹|主路径通过云端检查，继续做手感对照|[键鼠与试笔](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52565304509) · [笔迹与 GPU](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52566076609) · [合成基准](performance.md)|
|3 分块与调度|主路径通过云端检查，实机内存上限待验|[16 位图层与任务调度](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52568408647) · [预算与大比例缩小](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52568781852) · [磁盘历史](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52569391209)|
|4 工程|云端合成读写与应用联测通过，实际旧文件待验|[MDS 1](mds1.md) · [MDS 2](mds2.md) · [核心测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52571522233) · [整合](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52572630953) · [基准](performance.md)|
|5 协作|共享画布工作台和目录联测，设备互连待验|[传输](transport.md) · [像素合并](delta.md) · [协作](collaboration.md) · [目录](exchange.md) · [云端环回](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52576930001)|
|6 工作台与库|云端工作台与库检查通过，实机手感和后续专业面板待验|[工程库](gallery.md)、[素材库](materials.md)、[快捷键](shortcuts.md)、[调色](colors.md)、[多工程](tabs.md)、[界面耗时](performance.md)|
|7 专业工具|四批回退点已验证，功能逐项核对与实机表现待验|[阶段记录](stage7.md) · [命令](commands.tsv) · [滤镜](filters.tsv)|
|8 AI 与精修|双端已接入，离线模拟与云端编译通过，外部服务未验|[阶段检查](stage8.md)、[生成](generation.md)、[设备凭据](vault.md)、[Rat Image](rat.md)、[平板工具](creative.md)|
|9 验收|已验证分组回归、软件图形、模拟器和合成压力场景，真机验收单独记录|[合成验收](acceptance.md)、[本机诊断](diagnostics.md)、全功能核对、真机性能和长期稳定性|
|10 发布|预览构建和离线发布检查已接入，正式发布未放行|[构建与签名](release.md) · [更新回退](update.md)。真实验收、凭据及发布待授权，覆盖安装另行确认|

### 验证限制

本轮执行环境不使用个人电脑构建、安装依赖、回放或跑分。无法复测目标机旧版和新版的原始延迟、真实 S Pen 以及热降频。历史表有独立标记。云端不接收个人笔刷、素材、样本、原项目和凭据。

## 里程碑

- [stage-9k-contact](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9k-contact) 固定应用提交 `9517b92`。改进连续移动送达、选笔预热、PRBR 资源识别和触屏兼容说明。新增 Android 并排安装选项，保留旧应用的数据目录。[双端开发包](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52776088483)、[工作台与界面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52776082102)、[Windows 交互](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52778870694)和[Android 离线回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52776091473)均通过。跨平台像素、内存、排队压力及模拟输入限制见[验收记录](acceptance.md#选笔显示与数据保护)。个人设备记录留在本机。无正式签名与替换安装。

- `stage-9j-portable` 固定应用提交 `5ab1a5a`。[双端预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52766379920)、[完整回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52766840795)、[安卓 64 支合成笔刷](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52766457361)、[Windows 保存重开](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52769852853)通过。进一步核对了跨 CPU 的 24 份正式笔迹文档和进程退出时的内存分配。详见[验收记录](acceptance.md#同一版应用的交叉检查)。这批开发包不使用正式签名。

- [四种工作台与可编辑滤镜](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52760885254)已验证各布局的 443 个命令入口和两种位深的 190 个滤镜。详见[验收边界及逐项数据](acceptance.md)。[Windows 两次退出](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52762256282)及[Android 重启后续画](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52762257737)通过。当前仍为开发包。

- [完整工作区并行检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52757549650)在 bf1f302 通过。10 组常规测试共 2,220 项。另有 3 组界面回读、真实绘制与临时反馈交接、可选诊断、离线验收、软件 GPU、第二套 PSD 解码器、工具链和静态检查。分组规则和案例详见[验收记录](acceptance.md)。
- [离线安卓模拟器](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52755284242)在独立调试包中验证生成笔刷、绘画、撤销与重做、保存重读以及双指操作。另有 [Windows 原生模块](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52756559598)、[四种布局的合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52756808009)、[长距离跳笔](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52756814823)与[剪贴图层取样](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52757279496)。合成回放和原生模块测试不能确认实际设备时延。

- [stage-9i-pigment](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9i-pigment) 标记 1e4660a。[两端构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52744872786)中 Windows 三组共 1,022 项检查通过。[成品程序](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52747824764)回读横线的 404 个点，最小化还原后相同，编辑菜单粘贴合成 PNG 到新图层。分离画笔颜料与图层混合，支持 25 种模式。[GPU 读回](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52744564196)与[协作回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52744564155)分别校验。
- [共享核心检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52745500914)在 4234faa 通过 1,936 项。覆盖局部笔迹快照、共享撤销目录及不可见图层行压缩。[读写与退出](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52745112305)覆盖未确认草稿、后台载入和取消退出，随后增加 [MDS 1、PSD、PSB 与 ORA 逐行读取](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52745575305)。[绘画与内存](acceptance.md)提供可重放的合成数据规模和计时边界。
- [Android 35 多进程模拟器](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52742423671)增加迟到手指与连续吸色、取消和重新按下的图像验证。[试笔与触控](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52746060787)覆盖调节时显示笔样、擦除背景和失焦释放。[低频喷枪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52746459995)覆盖 1 Hz 定时和迟到的真实输入，另验证[协作一致性](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52746460140)。
- [stage-9h-layers](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9h-layers) 标记 8d39027，含图层面板、滑动和蒙版交互。[双端构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52738980423)中 Windows 975 项通过，[成品程序](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52741567320)通过窗口检查。后续 [512 层与涂抹弹层](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52740597147)独立计时，[窄屏布局](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52746852869)核对 752 至 860 宽竖屏按钮。实际设备记录单独保留，公开记录只含云端合成检查。

- 68bb6b4 的[软件 Vulkan 合成](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52740084605)共 10 项，包含图层调整的 16 位读回、色调分离、蒙版、组、局部变更与静止复用。[工作台输入和显示 263 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52740085361)覆盖后台建表、每个输入码位、编辑后切换和预算回收。[编辑与格式 427 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52740084425)验证 CPU 回退和存储语义。详见[技术说明](architecture.md)。

- [stage-9g-smudge](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9g-smudge) 标记 9c2ad93。分开涂抹强度和流动，桌面、平板及悬浮工具栏可直接调节模糊、拉色、流动、采样可见下层。[两端构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52735367491)中 Windows 948 项检查通过，[成品窗口检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52739367435)验证画板、最小化后还原及剪贴板 PNG。
- 后续 [Android 35 三进程回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52738202967)验证编号快速复用、重复按下与取消。采样确认红色临时线确实出现，取消后恢复白纸，重开仍有原先四笔且无重复恢复稿。[图层面板](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52737050158)含右手平板与左手悬浮窄栏，[手势](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52739063118)覆盖先后次序和掌触取消。
- [存储 179 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52737664266)和[工作台编辑 115 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52737664323)覆盖关闭时的新笔迹、嵌套原稿与恢复日志交接。只允许丢弃确认时的版本。旧 MDS 中损坏附件按引用隔离，MDS2 画廊取样包含跨边羽化。
- [随机翻转与笔刷映射 359 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52739668333)、[Vulkan 笔尖读回](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52739668389)和[协作 54 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52739668625)包含高级动态、ABR、SUT 系列与旧数据降级路径。[绘画对照](acceptance.md)增加 12 组宽笔刷、160 组保存重开、48 组定时送样与 512 层缓存测量。均使用合成数据。

- [stage-9f-masks](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9f-masks) 标记 1b46ebf。[两端构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52728280816)生成 Windows x64 及 Android ARM64 预览，Windows 900 项测试通过。[成品窗口](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52731339027)回读水平笔画的 404 个采样点，最小化后恢复再检查，并通过编辑菜单把剪贴板 PNG 放到新图层。[Android 35 模拟器](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52728858108)检查了四笔、重开和吸色。测试均在托管主机进行。
- 后续改动已通过[笔刷 328 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732741972)、[蒙版及编辑 414 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732742015)、[协作 52 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732736525)和[界面及输入 220 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732736410)。覆盖纸面与逐笔尖纹理、桌面状态栏可重试保存和通道切换、平板图层多选及两条绘制路径的取消。各组可能包含相同用例。[性能记录](acceptance.md)另列图像笔尖、连续八笔与蒙版缓存配对测试。
- [原稿 169 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732490426)和[编辑 111 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732490505)覆盖从旧版与原生裁剪快照另取原件，验证撤销、重开与源数据不变。[安卓 JVM](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52732712634)增加同一手写笔编号复用后的过期抬笔和取消事件。
- [stage-9e-originals](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-9e-originals) 标记 f82ee9c。通过[共享检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52721754205)、[两端预览与 857 项 Windows 测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52722044288)和[独立桌面回读](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52725802692)，重开提取的 404 个采样点与预期一致。此标签早于之后的笔刷、蒙版和素材面板改动。
- [蒙版相关 298 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52725577271)覆盖跨图块高斯羽化、半径边界、默认白色蒙版、撤销、样式和导出。[Android 再次启动](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52725298584)复查四笔和取色，额外覆盖系统文件导入标识、完成后释放、无关缓存保留。

- [Android 35 三进程检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52723952830)通过。模拟手指在前景色圆点按下，拖至白纸实时预览，返回工具栏释放后保留红色。模拟笔在按下和抬起之间不发移动事件，分别成功取到白纸和笔迹。重开前后的四笔、回车打开、全屏切换、单工程和恢复副本检查也通过。
- [桌面菜单渲染](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52724208309)包含宽屏、分屏、小窗口、图像与窗口菜单。[143 项输入检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52724208231)含倾角轮廓、变换、手指吸色、菜单内滚动与画布缩放隔离。[107 项编辑检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52723277741)含真实主菜单点击、整图翻转和旋转、隐藏图层、选区、撤销及录制。
- [图像与原件检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52725299370)和[工作台检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52725298146)涵盖内嵌工程、旧版裁剪原稿、参考图、来源隔离、另存确认及取消。旧程序的真实用户文件仍待核对。
- [1,796 项检查及 192 张合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52719741822)覆盖[原稿显影](camera.md)横屏和竖屏、合成传感器数据和可取消的参数预览。更早的 [Windows 窗口回读](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52716917106)中，最小化恢复前后均保留 404 个变化像素。

- [安卓跨进程验证](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52715658144)通过。Android 35 x86_64 模拟器内实际拒绝并发写入、释放后重试，另在原生应用中新建并反复写入同一工程。旋转、切后台、无测试组件启动后，在不同进程点开原件核对了三笔。另核对主设置和上版设置两份文件存在且非空。文件锁与工程目录修复已包含在 [53c9143 双端预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52714628044)。同步验证的 Windows 837 项含隔离桌面上的实际剪贴板交接，覆盖 16 位 PNG、带透明通道的 Windows 位图、过期请求和取消。
- [1,753 项检查及 190 张界面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52715655662)含三工具的合成纸纹参数、图案、闭合填色、旧预设与动作重放，以及多页和 CMYK 透明 TIFF。另见[同机分项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52715966894)。重复纹理坐标的倒数算法部分场景慢于原实现，保留在对照测试中。

- [1,734 项合成检查与 187 张界面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52712900399)通过。含移动端工程及资源库的跨进程锁适配、主动复制或粘贴系统图片的应用逻辑，以及宽笔末包直接写入。另有[连续八笔的同机回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52712904878)，各位深、笔型和视图的三种路径均核对正式像素及历史，见[性能和条件](acceptance.md)。
- [闭合涂色与连续图案](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52710725985)覆盖 8 位、16 位、跨分块、选区、对称、蒙版、撤销、取消与后台任务中断。另有[工作台资源回收](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52708300502)与[首次模拟器检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52709258263)。首次模拟器检查只涵盖同一个进程，无法排除重新启动后工程缺笔。
- `stage-9d-brushes` [1,661 项回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52705195519)和[Windows 原生窗口检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52707597313)通过。用合成图片和鼠标在实际 Win32 窗口画线，最小化还原后 404 个变动像素均可读回。此批早期安卓包存在增量保存风险，勿用于原件。
- `stage-9c-dual` [双笔尖与工作台联测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52701483922)及[双端编译](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52701487443)通过。

- [工作台 1,581 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52700246606)和[安卓预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52700264856)通过。覆盖手指长按取色、触绘和侧键切换、16 位工程复制图层后保留画布外内容。另有[181 项更新检查、67 项 Windows 发布检查和 9 组双端发布演练](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52700246551)。
- [双笔尖相关回归 1,493 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52699191923)通过。包括联动与独立间距、双蒙版、倾角与压力控制、撤销重开、旧消息字节布局、以完整像素同步扩展笔迹。合成数据未包含个人笔刷。

- `stage-9b-feedback` [Windows 全部测试和双端独立预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52694918170)通过。逐笔诊断可手动开启，默认关闭。临时构建留存五天，未作为原位更新发布。

- [1,547 项检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52696098106)和 183 张合成界面，涵盖画笔参数、导入混色、长笔反馈、恢复副本、窄窗口和三种触控工具栏。自动推送去掉重复预热绘制，手动完整检查保留逐帧绘制。另见[笔迹和界面分项](acceptance.md)。
- [安卓迁移与原生输入单测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52696970529)和[168 项离线更新检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52696940645)通过。安卓预览仅读取显式选择的导出副本，同包旧库、实际证书链及真机更新仍待验证。详见[安卓旧库](android.md)和[更新工具](update.md)。

- [输入包边界回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52686209149)和[独立对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52686211706)通过。模拟逐点输入的新样本帧中，收到全部正式像素的比例从 81.9% 提高至 98.2%。批量输入该比例从 91.5% 变为 91.6%。[测量范围](acceptance.md)不含物理面板。

- `stage-9a-recovery` [工作台检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52685447224)和[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52685456730)通过。[密集图层复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52685449783)对 42 次独立恢复续写逐层核对，整轮进程写入量下降 76.3%。保存完成 P95 略有增加。

- [桌面停靠与涂抹](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52681889663)通过 1,497 次检查，产出 170 张合成画面。[密集图层](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52682764752)和[帧调度](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52683743427)对照通过，详见[第九阶段记录](acceptance.md)。[画笔和界面联测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52683741889)覆盖两种位深的分批接收、失去绘画线程后的重放及可选诊断。

- [stage-8b-tablet 双端预览](stage8.md)已通过原生构建。后续[性能对照](acceptance.md)包括软笔、纹理和涂抹，另有 64,000 点测量矩阵、定时采样和 18 层六种尺寸的稀疏工程核对。完整高分辨率画稿测试继续进行。

- [第八阶段](stage8.md)已接入 NovelAI 面板和精修框。当前[命令台账](commands.tsv)有 443 项已接入、26 项按范围排除。接入表示入口能进入相应的操作流程。独立验收仍覆盖交互细节、像素、旧文件与设备。

- [合成服务和精修文件](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52662648023)检查断线查询、取消与预览缓存。[候选混合与合成](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52661987112)覆盖 8 / 16 位、蒙版、工作区和导入恢复。[双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52660928431)覆盖系统密钥接口与工程数据分离。

- `stage-7d-workspace` [双端预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659948379)使用同一提交。下载链接、签名及试用范围见[阶段记录](stage7.md)。

- [1,222 次合成测试通过，105 张合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659341154)和[双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659343814)验证了旧画笔设置按位深分派、协作笔迹的实际采样约定、敏感字段及输入法的编辑隔离。通过并不表示所有旧版纹理、纸张和湿边混合都已相同。

- [工作区与输入检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52629908354)共 1,216 次测试通过，另有[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52629911131)。实测合成窗口中的分栏、调高选项栏、方向键微调、转屏、自定义分区的独立高度与取消手势，核查输入法组合文字、返回和实体键。参见 [ARM64 和 x64 单核结果](cpu.md)。

- [1,088 项合成检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52626160087)通过。验证经典笔采样、压力、角度和对称绘制，检查快速切换不同控件时不会把选择预设误判为双击。通过[设备偏好](preferences.md)面板按组迁入设置，读取、预览、应用相互独立。旧版没有通用设备偏好导出文件，暂不自动读取个人目录或用户浏览器数据。

- 后续批次记录见[专业工具联测](stage7.md)。[云端输入、涂抹与缩放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52622969454)、[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52621116791)分别通过。详见 [CPU 实测](cpu.md)与[分层文件读写](performance.md)。当次命令台账中 441 项已接入，2 项 AI 待接入，另 26 项动画和漫画专用编辑按范围排除。接入数量仅表示分发可用，具体行为与手感另验。

- [847 项云端测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52609568851)通过，涵盖区域编辑、动作录制、批处理和带嵌入原稿的 PSD。独立解码器读取合成数据、图层复合和智能对象，使用全新生成的测试图像。

- `stage-7c-history` [819 项云端测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52607745321)和[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52607747875)通过。历史、测量、图层复合、修复、液化工作台及[隔离预览包](stage7.md)已可用。前述结果仅反映云端合成数据，未验证安装覆盖和真实手写笔输入。

- `stage-7b-guides` [756 项云端测试及 60 张合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52603677595)与[双端原生检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52604387771)通过。369 个命令已接入，测量、历史、修饰工具及区域编辑界面继续开发。

- `stage-7a-tools` [666 项测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52598823666)通过。[Windows 和 Android 预览包](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52599960961)与正式签名、应用数据隔离。

- `stage-6-workbench` [447 项检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52587275490)通过。工作台支持四布局、双视图、色板交换和原生混色采样。30 张合成画面包含分屏、横竖屏及主题切换。命令台账 146 项接入真实操作，297 项待迁移，26 项动画和漫画编辑按范围排除。[第一批原生包](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52585824130)基于较早的同阶段提交 81d1a57，未包含多工程分屏。

- [418 项检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52584989972)覆盖四布局、调色、工具浮窗、DPI 和手势。鼠标、手写笔、手指在三种触控布局均可直接拖动前景色到旋转和镜像后的画布，松开提交一次，支持失焦取消。另见[笔尖半透明叠色回归](performance.md)。

- `stage-5-sync` 记录双端协作、独立文件授权和目录操作的回退点。[补充检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52578952427)覆盖迟到回执、断开保护、独立绘画与共享状态。此前[独立预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52577325691)包含配对与协作核心。新画笔混合模式改变了实时笔迹格式，协作要使用同版本的预览包。

- `stage-0-inventory` 记录旧版范围、阶段计划、历史基线和私有资源排除规则。
- `stage-1-prototype` 跑通了 27 项 Linux 主机测试和 1 项独立软件 Vulkan 离屏读回。渲染器为 llvmpipe。另有 Windows 7 项原生用例及安装程序、便携 ZIP、EXE。Android 初次运行缺少 sdkmanager 路径，显式配置后 JNI、Java 测试、ARM64 APK 的 v2 签名和 zipalign 均通过。预览签名是临时测试签名，不保证不同运行之间可覆盖。该里程碑只有内存画布，不用于保存作品。
- 按 0.10.19 现有视觉和操作手感对齐。桌面参考颜色、属性、图层三组并列的最新侧栏。手写笔需对照压力曲线、笔距、防抖、方向和收尾，手势需对照单双指转换、触点交叉、长按、轻点、直角吸附与缩放锚点。原型画面和云端合成输入不能代替最终比对。
- `stage-2-ink` 保存 130 项云端检查通过的代码。包含 CPU 正式笔迹、预览采样、压力和方向动态、试笔画布、离线笔刷库和 Vulkan 软件适配器的干笔、纹理、涂抹、橡皮与湿色读回。独立测试了 [Windows 和 Android 构建检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52565732409)。大笔尖和积压的临时预览有显存预算，正式计算保留原始轨迹。旧版具体笔刷和硬件手感仍待在设备上对照。
- `stage-3-projection` 的 191 项检查覆盖 27 种图层混合、稀疏蒙版、图层组、剪贴、选区覆盖率、低倍缩放、显存不足回退、动态任务队列、冷热撤销、笔迹尾部与旧参数数值对照。图块按 128 像素页存储，GPU 根据视口和预算分批处理。启用暂存后，仅在本地归档成功时释放对应历史版本。任务内存预算和合成缓存上限分开计量，均不代表整个应用的进程占用。暂存盘不可用或超出限额时仍会按资源上限淘汰较早记录，当前画布始终保留。
- `stage-4-projects` 的 243 项检查覆盖旧工程迁移、增量提交、恢复、部分损坏、跨工程保存、陈旧写入保护、休眠后撤销和六张软件 Vulkan 合成画面。导入原件只读，副本另存。应用私有的恢复记录允许空闲时整理，用户工程的版本整理需要明确选择。旧版附件和老效果的限制见格式说明。
- 工程管理原生包验证中，Windows [首次预览](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52572825044) 复现了打开读取句柄时整理存档被拒的问题。[修正后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52573979493) 保留原锁与旧读者，Windows 原生测试、EXE、便携压缩包和安装程序均通过。原先同一运行的 Android 已通过。全部为独立临时预览，不使用正式密钥。
- [306 项检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52576930001) 包括电脑和两份平板状态加密环回、共享画布内的撤销重做、断线重连、手动同步、电脑辅助运算和八份合成画面。进入绘画与界面交互时限制后台调度，笔迹、工作队列和协作回包通过原生事件唤醒下一帧。新界面计时与真机边界见[基准](performance.md)。

- [387 项云端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52583437890)验证库、快捷键、掩码与对称采样，覆盖保存冲突比后台加载优先的处理顺序。同提交的 [Windows 和 Android 编译检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52583440267)通过。调色和四布局完整工具栏在此提交后接入，需另行验证。
