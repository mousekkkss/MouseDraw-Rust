# Alpha 2　工程、输出和连续大笔触

接续[上一轮压力复测](alpha2-limits.md)。本文记录各项改动所在阶段的独立实验。每个结果都限于所列环境和提交，不能跨作业相减来估算整版收益。两种架构分别使用标准 Linux x86-64 和 ARM64 托管运行器，使用合成素材。ARM64 数据不表示平板的帧率、触笔延迟或功耗。

## 低内存下的文件安全

### 工程记录与保存

MDS 中每个块原本同时保存键和一个含相同 32 字节摘要的描述符。现在按完整摘要查找描述符，校验、替换、去重与写入顺序不变。首次发布直接转交已通过验证的表，避免构造第二张大表。增量写入仍先保护旧目录，再提交新记录。

[首次保存交替对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53163576563)的起点为 `1f52036`，每版三次，分开编译并验证二进制摘要。表中为 65,536 个块的中位数。槽位按实际可用容量估计，散列表控制字节、分配器保留和其他工程数据不计入下限。发布耗时只计交接步骤。

| 架构 | 表项下限 MiB | 发布后遗留的第二张表槽位 | 交接 ms |
| --- | ---: | ---: | ---: |
| x86-64 | 19.25 → 6.125 | 114,688 → 0 | 8.574 → 0.488 |
| ARM64 | 19.25 → 6.125 | 114,688 → 0 | 7.469 → 0.573 |

[精简摘要前](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162408904)和[精简后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162952703)的 8K 工程含 3,215 条记录。3,584 槽从 315,392 降到 200,704 字节，重开时保持。该数字是每槽 88 → 56 字节带来的 112 KiB 变化。页面复用与回读独立验证，未把表项下限当成进程 RSS。

### 错过最后一笔的两条恢复路径

- [安卓暂停前后的排队保存](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53159654425)有 3/9 失败。旧写入尚未完结时，新笔画已产生下一修订。暂停调用把五秒无返回当作整个流程结束，渲染循环退出时下一版仍在等待。改为观察对应写入的进度，区分排队、持久化和明确失败，暂停期间无需屏幕刷新。保留超时保护。[定向复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53160232165)、[退出复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161536269)与[多阶段恢复](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161721620)。
- [自动保存故障注入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53160748304)暴露 5 个内存预算恢复或独立副本失败后卡在旧修订的情况。仅自动保存到应用库的任务在失败后延迟 5 秒重试。继续保护显式路径、冲突和旧文件，用户发起的导出不会被静默重放。[修复后复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161536306)与[存储回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161536386)。
- [192 MiB 地址上限的并发写入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162039645)中，有一次五笔全部结束，暂存仍在第 548 条记录失败。别名索引已先释放，原先只有释放索引的那一刻才能拆分记录叶。现在总引用含选区不超过 8,192 且父目录已存在时，允许尚未写入的新叶在分配失败后拆成四记录的小块。已拆分、取消、首块、超限或再次拒绝时仍保留旧档。[四项回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164551637)直接覆盖第 548 条、隐藏 RGB、旧档回读和拒绝边界。同一作业另有一次申请 24 字节时中止，单独追踪。

### 索引图与色表

[索引 PNG 对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53159339105)以 `1f52036` 为起点。按工作区预算选择完整缓冲、单帧复用或两遍分行处理。每项三次，比较解码宽高、调色板顺序、透明度和所有像素索引。下表是进程峰值 RSS / 导出毫秒的中位数。首列高预算样本为参考，**32 MiB 预算下旧版均拒绝导出**，不能据此计算同一预算的耗时加速比。

| 架构及合成画面 | 高预算 MiB | 旧版高预算 MiB / ms | 新版同预算 MiB / ms | 新版 32 MiB 预算 MiB / ms |
| --- | ---: | ---: | ---: | ---: |
| x86-64 4096×3072，24 层抖动 | 128 | 79.11 / 1109 | 68.93 / 1106 | 9.72 / 1350 |
| ARM64 同上 | 128 | 77.57 / 791 | 67.82 / 786 | 8.42 / 912 |
| x86-64 8192×8192 | 512 | 334.63 / 1463 | 328.34 / 1444 | 9.64 / 1491 |
| ARM64 同上 | 512 | 333.01 / 1058 | 327.04 / 1016 | 8.28 / 1128 |
| x86-64 16384×2048，抖动 | 256 | 173.82 / 1443 | 168.64 / 1468 | 9.84 / 1447 |
| ARM64 同上 | 256 | 172.22 / 1054 | 167.29 / 1047 | 8.56 / 1095 |

两遍处理会多次合成。分行压缩的文件长度也可能不同，8K 案例为 5,737,732 → 5,754,550 字节。[工作区的一次失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162409084)是检查器重新生成 sRGB 配置时跨越秒边界。[复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53163924921)对照固定的 ICC 字节，另测自动创建时间的上下界以及跨分钟的两份指定配置，保留所有索引逐字校验。

[小色表同机对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53160331489)从 `85a896c` 开始。4K 单层、32 MiB 工作区、抖动开启，精确颜色命中小型查找表，超出区间仍使用原量化器。三次中位数如下。

| 输入色数 | x86-64 ms | ARM64 ms |
| ---: | ---: | ---: |
| 8 | 267 → 138 | 375 → 214 |
| 128 | 2140 → 205 | 2678 → 299 |
| 256 | 4208 → 224 | 5042 → 318 |
| 257 | 227 → 217 | 370 → 365 |
| 4096 | 459 → 457 | 608 → 606 |

### 无损 WebP 和分配失败

[首帧前剩余 4 MiB](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53159950441)时，JPEG、WebP 和预览申请大缓冲会令进程中止。现在逐项检查尺寸、乘法和实际预留结果。[两种架构的六个案例](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53160668017)均安全报告限额，临时文件为零，同进程仍能生成小预览。[校样输出的有界写入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53159951070)也修复了容器按两倍扩容越界和 seek 后申请失败。[回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161334475)中上限 76,458 字节不再因增长到 65,537 而申请 131,072 字节。

另外，拿到首帧后旧编码器仍会申请大块内存。现在在有设备预算提示或 Linux 地址余量不足时，以原 RGBA 帧、前一行和上限 64 KiB 的字典生成无损 VP8L。保留透明像素的 RGB、ICC 和 XMP。较宽裕的路径继续使用原编码器。参考 [VP8L 位流](https://developers.google.com/speed/webp/docs/webp_lossless_bitstream_specification) 和 [RIFF 容器](https://developers.google.com/speed/webp/docs/riff_container)。

[旧编码器](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161128677)和[带受限路径的编码器](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162612425)使用 4096×3072、首帧 48 MiB、每个条件独立进程。额外余量由地址上限指定，峰值为整个进程 RSS。表中每格对应一次受限运行，宽裕对照三次取中位数。

| 首帧后额外余量 MiB | 旧 WebP | 新 x86-64 MiB | 新 ARM64 MiB | 新输出字节 |
| ---: | --- | ---: | ---: | ---: |
| 4 | 两端中止 | 55.90 | 55.04 | 129,616 |
| 64 | 两端中止 | 55.90 | 55.04 | 129,616 |
| 128 | 成功 | 55.87 | 55.02 | 129,616 |
| 384 | 成功 | 133.38 | 132.54 | 30,850,892 |

新输出均可解码、像素摘要一致、无残留临时文件。这个规则图案对预测器有利，文件大小不能推广到照片或任意画作。[独立读取](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162952445)每种架构再测 8 个样本，包括单像素隐色与 16,384 高的窄图。[编码器单测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162612574)和[首帧前拒绝复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162612688)独立执行。

### 首帧之后的彩色配置和校样

- WebP 导出测试用两张 128² 和 384² 画布，内嵌 8 MiB 合成 ICC。可用地址余量为首帧大小加 4 MiB 时，[旧路径](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166252711)为配置再申请 8,388,608 字节而中止，每次留下 1 个临时文件。[改为借用已有配置](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167446098)后，在 x86-64、ARM64 上四例都完成，逐一核对 16,384 或 147,456 个像素及完整配置，临时文件为零。首帧加 32 MiB 的四个对照在两版上均完成。
- 双窗校样测试用 2048×2048 的 16 位稀疏工程。[修改前](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166770803)只剩 20 或 40 MiB 都会在申请 16,777,216 字节时中止。[将显示颜色直接写入目标帧](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167601176)后，40 MiB 和 128 MiB 情形两架构均生成两张校样，逐一核对 8,388,608 个显示像素。20 MiB 时两架构均显式报预览内存不足，退出该次预览，随后同进程生成并校验 16×16 的新双窗校样。原 2048×2048 请求计入安全拒绝，不算完成。界面不再显示旧图冒充最新结果。
- 复现用 `post-icc-prior`、`post-proof-prior` 及对应的 `-safe`。另跑了[独立 WebP 读取](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168030518)和[后续编码检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168030017)。全程未使用外部画稿。

## 纹理笔刷在受限内存下的首包和收笔

### 同时保留四张显示帧

对受限的单工作线程画笔，页面可同时供笔尖计算和旧帧读取。单色笔尖保留精确的 16 位覆盖量与独立的浓度峰值。完全空白的层仍可直接使用一张 A16 平面。取消、覆盖、旧帧延迟读取和正式历史均独立验证。

使用 `precision.yml` 的 [paired-tint](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161334421)（1024 px 对 `41739b5`）与 [paired-jumbo](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165168111)（2048、4096 px 对 `2657b88`）。每版三次，同机交替，四包均保留可读取快照。以下为 16 位、带纸纹的位图笔尖、底图有多种颜色的样本，裁至 1667×1219、2741×1953 和 4227×3603。每一列单独取中位数。读取包括四次直接读取，合计为各次读写和的中位数。最后的逐字校验、延迟读取与撤销重做不计时。

| 架构 | 笔径 px | 峰值 RSS MiB | 第一包 ms | 直接读取 ms | 读写合计 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| x86-64 | 1024 | 64.77 → 47.71 | 36.70 → 13.86 | 0.06 → 24.65 | 274.32 → 243.11 |
| ARM64 | 1024 | 63.29 → 45.90 | 37.91 → 12.04 | 0.06 → 18.45 | 266.03 → 231.31 |
| x86-64 | 2048 | 166.29 → 110.63 | 143.10 → 52.75 | 0.11 → 55.64 | 652.75 → 545.56 |
| ARM64 | 2048 | 164.43 → 109.03 | 129.58 → 39.22 | 0.11 → 43.59 | 559.62 → 446.76 |
| x86-64 | 4096 | 498.27 → 312.61 | 573.29 → 197.90 | 0.35 → 177.59 | 2195.25 → 1404.74 |
| ARM64 | 4096 | 496.74 → 311.00 | 509.65 → 147.35 | 0.34 → 134.82 | 1872.41 → 1089.83 |

代价是读取时需要合成。大量反复全图读取可能抵消收益，因此普通高内存多工作线程路径不强制使用这一策略。这里的第一包耗时是 CPU 处理整片笔迹的时间，没有包括真实屏幕显示和笔尖采样，不能推算 S Pen 的延迟。

### 一笔节省内存后还要能接着画

`shallow-extra` 的 `rgb4` 使用 512 MiB 设备配置、352 MiB 进程上限、4K 方形画布、48 层、16 位。每轮依次画纹理、纸纹、单色位图、彩色位图和正片叠底，再暂存、撤销五次、重做五次、保存重开。采用 240 次/秒的合成输入与 120 Hz 帧时钟。每支笔 33 个事件。显示与正式画面均保留独立验证。

1. [早期连续 18 轮](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53156966564)均需重放正片叠底。独立块目录按需分片，符合条件的首个印记从不可变原始笔尖、相位和纸面重建 A16，避免从缩放、舍入后的可见权重反推。[分配跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53157928386)中 6,861 块计费 1,921,080 字节，单独存 A16 需要 14,051,328 字节。[首轮修复后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53159033959)18/18 直接完成。共享纸面必须同时核对轴、取样方式、有效纹理强度和视图，[精确回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53163576552)含有效笔触参数与预设参数不一致的情况。
2. 扩大单色笔尖覆盖后，[下一支彩色笔](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53161334434)改为 6/6 需要重放。[诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162408885)显示第三笔后活动层由 61,443 增到 91,028 KiB。原可用单色加透明度或保留一个可变色通道和透明度的页面，在收笔时被展开成整张 RGBA16。第四笔首包随即无法再申请 8 KiB。
3. `1e8e119` 对完成的扫描带和仍在显示的图块逐像素验证。只有每个可见颜色通道和透明像素都可无损表示时才使用 32 或 64 KiB 页面。[再次跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164794344)中活动层回到 61,443 KiB。[六轮普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164376312)均直接通过。两次不同运行器的彩色笔首次可用中位数 1933 → 696 ms，整笔 1938 → 2167 ms，不能据此断言总体更快。[并发回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165986070)覆盖另一读者先完成升格或 A16 收口的情况。
4. [8K、128 层、4096 px、384 MiB](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164377257)六轮均未重放笔触，三轮需索引扫描。[4K、48 层、2048 px、224 MiB](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164794494)六轮均完成，其中四轮重放彩色笔，一轮同时回退扫描。这两项仍需跟踪。

### 192 MiB 地址上限

应用按 512 MiB 档运行，8K×8K、128 层、16 位、1024 px。每轮新进程。保留正式文件校验、所有输入和完整历史。诊断版启用额外记录，分开统计。这里的“直接”同时排除整笔重放和暂存索引扫描。成功重试不会抵消另一个进程的失败。

| 阶段 | 轮数 | 直接 | 仅重放 | 仅扫描 | 两者 | 失败 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [早期普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53160091896) | 30 | 27 | 0 | 1 | 1 | 1 |
| [调整交接后诊断版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53162039645) | 30 | 24 | 4 | 0 | 0 | 2 |
| [修复目录叶后普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164639160) | 30 | 26 | 1 | 3 | 0 | 0 |
| [同提交诊断版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53164706935) | 30 | 27 | 3 | 0 | 0 | 0 |

早期普通版中止于分配 69,064 字节，大小对应下一支合成彩色笔的纹理申请。重放成功后交接会尝试为下一步保留不触碰物理页的短暂地址窗口。第二行失败包括第 548 条记录和一次 24 字节分配中止。后一例未取得匹配堆栈，五次调试器回放未重现，不能由申请大小判定具体调用方。较新的 60 轮通过并不排除极端内存碎片引起的低概率失败。

复现时在开发分支分发 `precision.yml`，设 `suite=shallow` 或 `shallow-trace`、`tier=512`、`scenario=2`、`repeat_tight=true`、`paced_paint=true`、`tight_trials=30`，选 `build_probe=normal`。按同一序号关联日志的 `profile`、`pressure_counts` 和 `scratch_scans`。其它对照使用 `paired-ledger`、`paired-index`、`paired-swatches`、`encoder-guard` 与 `vp8l-verify`，无需实际画稿或外部笔刷。

### 同机交替复核与内部回退

[4096 px 交替测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165299822)使用 `tight-adaptive` 对 `2048956`，每版各 4 轮。统计整笔重放和暂存扫描的发生轮数，任何一种出现都排除在“直接”之外。峰值 RSS、彩色位图首次可用、正片叠底抬笔后等待、5 支笔耗时之和分别取四轮中位数，含重试。测的是应用接收工作线程结果的时刻。

| 画布和架构 | 直接 / 4 | 峰值 MiB | 彩色笔首次可用 ms | 叠底收笔 ms | 五笔合计 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 4K 48 层 x86-64 | 0 → 4 | 274.3 → 242.2 | 1916.8 → 704.5 | 1075.5 → 942.1 | 5459.5 → 5651.9 |
| 4K 48 层 ARM64 | 1 → 4 | 266.4 → 238.0 | 1883.4 → 612.9 | 842.0 → 750.5 | 4804.9 → 4892.6 |
| 8K 128 层 x86-64 | 0 → 4 | 316.2 → 298.5 | 2021.0 → 738.1 | 1241.9 → 1046.2 | 5964.9 → 6086.6 |
| 8K 128 层 ARM64 | 2 → 1 | 318.2 → 275.7 | 1350.3 → 671.3 | 933.7 → 821.3 | 5330.3 → 5309.7 |

四组在两版均完整结束。新路径更早看到笔迹，但五笔总时长三组略增。8K ARM64 新版有两轮重放了正片叠底，另一轮扫描了暂存。新起进程的普通 x86-64 长组在 [4K](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165986290) 和 [8K](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165986088) 分别 18/18 直接完成，最大 RSS 分别为 237.73 和 291.89 MiB，不能替代 ARM64 的结果。

在 8K 存储压力测试中，写入时已有 89,074 字节的压缩缓冲，但无法新增一张 128 KiB 原始页。现在有条件地复用缓冲容量，原有索引保持有效，失败仍可回退。[强制拒绝单测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167306870)覆盖容量不够时保留原数据。[同画布追加 18 轮诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167446360)中，15 轮无该类拒绝，3 轮首次申请被拒而原位复用成功。18 轮均未整笔重放或扫描索引，峰值 294.39 MiB。此处“直接”口径仅约束两种较大的回退。

[2048 px 交替测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166771595)用 `tight-interior` 对 `d413b52`，相同的 4+4 轮。限制地址空间时，第二个精细彩色印记的延迟读者可从不可变印记恢复显示。[修改前](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53165900973)和[修改后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166917344)的首轮第二包都覆盖到采样 5，2430 块中需继续保留原寄存器的块从 1901 降到 0。

- 4K 48 层、224 MiB 的 x86-64 从 4 次重放降到 2 次，彩色笔首次可用 833.4 → 479.3 ms，峰值中位数 139.8 → 144.3 MiB。
- 8K 128 层、256 MiB 的 x86-64 从 0 次重放变成 1 次，首次可用 150.2 → 129.3 ms，峰值 156.0 → 161.9 MiB。4K 满底 320 MiB 两版各 4 次直接通过。ARM64 三组两版均全数直接完成。
- 不同运行器的独立复测中，[4K 普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166916134)和诊断版各 18 轮均未重放或扫描。[8K、128 层](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168030091)、[4K 满底](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53166916300)、[16K、256 层](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168030142)各 6 轮也未触发这两种回退。调度时序、释放旧帧的时刻和可用地址空间仍可改变结果。

### 终态拒绝与真实笔尾

- [拒绝整页和首个分片](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167446626)后，旧版无法完成一个实际可由现有紧凑页表示的区间。现在重新验证整个有效平面，只有全部通道和透明像素仍然精确时才写入。[同一用例复验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53167601235)同时核对旧显示和不可表示的反例。[工作区测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168030019)通过 2,998 项，按默认设置跳过 180 项。
- 512 MiB 配置、192 MiB 进程上限、8K 128 层 16 位和 1024 px 下再跑 [30 轮普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168244848) 与 [30 轮诊断版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168153069)。普通版直接 26、仅整笔重放 3、仅索引扫描 1。诊断版分别 24、3、3。均无失败。诊断中第 3 支单色位图在写入工作页时发生回退，索引扫描都在新叶的第一个记录触发，已完成的记录数为 324、580、292。
- [中断与撤销的修复前复现](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168720539)有 6 项失败，含失焦、暂停、原生中断、强制结束、抬笔坐标丢失。直尺在短距离内还没确定方向就遇到中断，两个真实移动采样都没进笔画。现在只补送未决的真实样本，保留时间、压力和排线断点，不生成额外抬笔。正常取消保持撤销整笔。另一个失败是按撤销时刚好收到重试拒绝，之前的有效笔画也被撤回。现在逐笔核对请求目标，若失效的是较早一笔，仍允许撤销后续成功的那笔。
- [相同输入回归组](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169017100)修复后 471 通过、17 默认跳过，含前述 6 项。[工作区](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168955453)通过 3,012 项、默认跳过 180 项。

### 历史整理和独立恢复日志

[原整理写入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168720279)在页或索引映射表长大时没有处理内存拒绝。[新实现](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168793226)在放下该块的解码缓冲后按需尝试扩容。两类拒绝都验证旧文件逐字节不变、无额外文件、两个版本可读、恢复后再次整理和零变化追加。这里通过容量溢出注入拒绝，未要求系统分配巨额内存。

[嵌入草稿首次保存及追加](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169017087)在 12 MiB 调度额度下均被拒。48×32 的 16 位文档附加一个 448 KiB 的普通文本字段，按所有字符都需要最大转义来估计会误判。现在 UI 只读长度，后台在打开文件前按恢复日志自己的分块规则精算。[25 项保存回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169464727)包括首存、追加、降至 7 MiB 后保留旧日志及恢复到 12 MiB 后按原退避时间重试。[磁盘回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169465629)另验真实目录超限、取消、溢出分块和历史，[强制终止进程](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169465524)验证写入中断。上述 MiB 数字是任务预约上限，不能换算成设备总内存。
