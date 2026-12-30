# 笔触、素材与持久化专项验证

开发基线为 `25b7bd6`。数据来自公开仓库的合成输入。配对实验在同一进程交替执行，两次预热后取 11 次样本。涉及笔输入的测试另列样本数和计时边界。毫秒数只适用于相应运行器和测试场景。测试入口为 [Paired stroke tests](../.github/workflows/precision.yml) 和 [Synthetic benchmarks](../.github/workflows/performance.yml)。设备上的私人素材及数据不参与云端测试。

## 1. 跟笔和收笔

诊断面板分开记录收到点、送出、后台开始、计算结束、主线程接收、包含该点的提交和抬笔。点级计时和批次计时有各自的样本数。请勿直接相减不同分布的 P95。应用提交返回后还有系统合成和屏幕刷新。

[第一轮真实后台线程对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52804883540)使用 16 位图层、48 个运动或结束点，每组 8 笔，显示机会按 120 Hz 模拟。每次检查完整画布和撤销。在 24 点包上，按 4 ms 切成多批，单批计算 P95 从 10.495 降至 4.287 ms，但移动到模拟提交 P99 从 25.166 升至 33.613 ms。该策略已替换。后续实现只在两槽同空时分两批，抬笔保留全部剩余点。

[第二轮同机对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52806853670)的 24 点包在原算法下 P95 / P99 都是 16.862 ms，调整为两槽后均为 16.835 ms。2 点包从 8.430 变为 8.509 ms。这些差距很小。抬笔每组只有 8 次，其 P95 和 P99 均为该组最大值。

[两槽策略加就绪通知](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52807459014)把 24 点包从接收到发往工作线程的 P95 从 8.358 降到 1.711 ms，到后台完成从 15.073 降到 9.983 ms，移动到模拟提交 P95 从 16.804 降到 16.671 ms。另一次[交叉对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808017580)中，只开就绪补发时的移动 P95 / P99 从 16.895 / 24.979 降到 16.630 / 16.630 ms。2 点包的 P99 从 8.424 增至 8.545 ms，这些小包没有等待补发的点。合并整批历史点的单独试验很快，组合结果不稳定，保留为测试分支。Android 渲染 Looper 只在有窗口并确实读到新通知时非阻塞补发，帧流程继续负责提交最终结果。

## 2. 笔尖、湿混与散布

- [彩色纹理建立](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52806366023)覆盖八组大小、透明度、颜色和曲线组合。偶数边的等权像素使用专门的 2×2 内核，保留透明度加权和每一级舍入。P50 下降 15.6% 至 54.4%。
- [散布对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52807458942)覆盖两种精度、单头和多枚散布、固定纹理，以及 7 点和 49 点分包。12 组 P50 下降 44.0% 至 76.5%。只合并不依赖先前写回的接触，采样与随机顺序保持一致。
- [湿边对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52807946403)包含读取不可变底色的湿混和不混色的湿边。每个点仍按原序更新颜料，只延后边缘写回，最多累积 16 点，脏页达到上限提前解算。12 组 P50 降低 36.4% 至 60.0%。缺失完整底图时使用逐点路径。
- [跨覆盖页合并写入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52804522476)的 12 组图像用例像素相同，P50 变化较小，部分 P95 上升。不能据此认定所有图像笔刷都更快。

启用正式代码后重新交替测量，[散布 12 组](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808852236)中位耗时下降 41.1% 至 78.3%，[湿边 12 组](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808851875)下降 39.2% 至 61.8%。

## 3. 旧笔刷和素材

[格式回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805500897)保留缺失稀释量的专用默认值，尊重显式零值与指定纸纹。缺少内置笔尖原始图像时继续保留近似提示。用户可在笔刷选择器手选独立样本，确认预览后另存包含图像的本机副本。按来源身份校验，拒绝用同名文件自动匹配。原笔刷和独立工具选项保留。

素材卡片优先读取已有预览图，预读方向跟随滚动，回滚时保留有效结果。缩小网格时复用预算内清晰度足够的缩略图。可多选移入回收站、恢复或单项永久删除库内副本。删除卡片不会改动来源文件或作品中已有的像素。

[往返滚动](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52806853532)用 12 张独立合成 PNG，真实解码搭配固定的工作线程时间片。请求次数从 18 降至 15，解码从 14 降至 12，空白卡片与帧的累计计数从 7 降至 5。这个计数与显示器刷新时间分开统计。

[首屏 24 卡](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52807946340)使用相同的 300×108 合成笔刷条带。按实际 RGBA 大小计算的每帧限额为 720,000 字节，单帧峰值从 259,200 增至 648,000 字节。桌面和平板的空白刷新轮数都从 12 降至 5，累计空白卡片帧从 156 降至 70，解码次数仍为 24。低内存、正在绘画、原图放大时另有限制。屏幕尺寸、实际解码速度、素材大小会影响实机耗时。

## 4. GPU 合成和预览

[离屏回读](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805500897)覆盖 27 种混合模式、遮罩、剪贴和曲线。正常模式、完整覆盖且无遮挡的 RGBA 曲线直接使用四通道 16 位查表，逐个检查所有透明度编码。需要额外混合时回到 CPU。已驻留且保留上一版像素的图块只更新变化行。单行修改从 131072 降至 1024 字节。相邻图层仍用旧页时禁止改写该槽。

预览可非阻塞读取已预热的固定纸纹。就绪状态不明时使用正式像素。实例流追加时只发送新增部分，缓存上限为每槽 32 KiB 实例数据。正式笔迹的像素、撤销和文件仍由 CPU 层维护。

[改动前](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52803646494)与[改动后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805913611)各 208 个场景、2080 帧，全部场景的差异统计相同，642 帧包含预览，工作帧与正式帧的过冲和下冲均未越过测试阈值。部分场景只显示真实图层，未提交区域会有延迟。[视口回读](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805913300)中静态最大通道差为 0，移动参考最大差为 1 个显示码值。软件 Vulkan 无法推断实体显卡的速度。

[笔刷回读](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808849655)另测 8 和 16 位下 35%、79%、99% 及 100% 不透明度，预热纸纹、等价直接纹理与重复显示逐帧相等，覆盖缩短和追加实例缓冲的情况。

## 5. 多核与向量化

[双工作线程对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52804883577)中，独立区域按笔尖顺序并行处理。保留读取下层、依赖跨像素历史、湿边等情形的串行路径。逐像素核对单线程结果。

|16 位场景|单线程 P50 / P95，ms|双线程 P50 / P95，ms|
|---|---:|---:|
|256 px 序列|27.78 / 28.15|15.04 / 15.28|
|512 px 固定纸纹|69.94 / 71.11|36.52 / 36.84|
|512 px 变形纸纹|95.53 / 96.92|49.31 / 57.19|

[两种处理器上的内圈对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805505518)检查完整覆盖区间、原始浮点顺序以及编译产物中的向量指令。两端各 12 组 P50 下降，x64 有两组 P95 上升。16 位 256 px、无前缀的 ARM64 用例从 4.61 到 3.09 ms，x64 从 4.79 到 3.62 ms。另有[算术检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52804883370)和[跨平台工程一致性](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52804883891)。

## 6. 内存与换笔

[深层缩图](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52806853756)用两行临时缓冲生成第二级，后续放大时按需补回第一级。4096×4096 彩色样本缩图占用从 44,739,240 降到 11,184,808 字节，另需 32,768 字节暂存。首次缩图 P50 从 68.91 降到 50.91 ms。该数值只计算留存的缩图像素，不能直接推算进程峰值。放大回到半尺寸会有一次延迟生成的成本。

## 7. 长时间、存盘与恢复

[原始负载](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52803645568)和[调整后台保存后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52805913539)分别用 12 轮合成绘画，均有 960 笔、48,000 点、120 次自动保存和 120 次验证重开。两次运行使用不同共享主机，观察到收笔到工作线程提交 P95 从 0.518 降至 0.388 ms，P99 从 1.651 降至 1.136 ms，自动保存到观察到完成 P95 从 32.97 升至 57.52 ms。进程峰值约为 170.2 和 169.9 MiB。不能据此判断消除了内存增长或设备温升。

非当前文档轮流取得保存额度，绘画中或资源紧张时限制后台快照。已发出的请求继续收取结果，显式保存、当前工程和退出写回不受该额度阻挡。高温时停发闲时休眠，保留主动休眠及低内存释放。离线测试程序只在单独调试包启动，遇到热状态或内存压力会中断。其计时到应用提交返回为止。

[同一主机复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52807946420)在同一文件系统上重新编译基线与 `7bcc50a`，交替运行密集图层负载。每轮有 336 笔，42 次保存重开均通过。自动保存完成的 P95 见下表，未重现跨主机的明显差距。这四轮仍不足以说明每次写盘都更快。

|执行顺序|收笔到后台提交 P95 / P99，ms|前台发起保存 P95，ms|观察到完成 P95，ms|进程峰值，MiB|
|---|---:|---:|---:|---:|
|基线 1|31.020 / 41.312|0.016|150.359|1294|
|调整后 1|30.736 / 41.143|0.019|151.495|1302|
|调整后 2|31.002 / 41.428|0.018|160.473|1292|
|基线 2|31.552 / 42.320|0.017|161.253|1288|

工作内存下调时，只有尚未进入写入函数、修订未变的请求可以重试一次。真实存盘失败继续提示。暂停与重试撞在一起时，合并同一修订的相邻保存。调度器测试中的 16 MiB 为合成压力条件，用户设置下限未改变。

## 候选版本

- [共享引擎与 Windows 代码检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808849655)包含 861 项工作台常规测试和独立的离屏验证。[最终预览交接](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808851975)在启用湿边与散布后再次验证全部 208 组的差异统计与基线一致。
- [Android 唤醒回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52809376850)覆盖过期通知和回调中再次发出信号。Android 相对上述 Windows 候选只改动平台桥接与唤醒文件。
- [Android 常规启动](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52809379970)与[离线回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52809380778)通过。后者在 x86_64 模拟器的两种位深各用 64 个合成预设，共 5,904 个输入点，核对图层激活、手势、调色、笔径、撤销、重做与工程回读。回放入口在应用内部，未覆盖实际触笔硬件和系统输入队列。
- [候选版本持续绘制](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52808851733)耗时 241 秒，重复 960 笔、48,000 点、120 次保存重开和串行像素核对，全部通过。收笔到后台提交 P95 / P99 为 0.605 / 2.196 ms，高于基线。自动保存完成 P95 为 32.015 ms，进程峰值约 170.9 MiB，结束常驻约 162.8 MiB。测试使用稀疏图层，未测全幅持续覆盖。
- [分组内存检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52811389021)分 20 组运行原生库测试。每组先检查 LeakSanitizer 能否发现故意遗失的 173 字节，全部通过。检测范围为 Linux 测试进程退出时仍然失联的分配，不能据此排除运行中的缓存增长、驱动占用或低内存终止。
- [持续换笔](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52812108093)使用独立进程检查 6 轮和 8 轮生成样本。每个位深分别有 192 和 272 次导入绘制，合计 928 次全都改变了图层修订。包含控制笔在内共计 39,360 个输入点。另核对每支笔每个位深的尝试与修改次数、单调轮次时间、两次撤销重做和工程回读。此测试不要求每个点单独产生不同的像素。
- [Windows 发布模式](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52811259475)的工作台 879 项通过，24 项默认不执行。前次构建中，测试在两个位置分别计算同一个三角函数，得到相差一个浮点末位的倾斜值。改为记录传入值并逐个严格比较，保留每个压力、倾斜和位置样本检查。此修正仅涉及测试文件。Android [应用](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52809380131)和[独立离线包](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52809379964)来自提交 `716873e`，Windows 来自 `0655c02`。
- [Windows 窗口交互检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52814626023)使用上述便携包。在新进程中恢复工程时，抽查区域与重做后同为 404 个着色采样，撤销后为 0。另核对独立导入、来源不变、从编辑菜单粘贴 PNG 到新图层、两次正常退出及退出后的文件。以上均为开发预览验收。
