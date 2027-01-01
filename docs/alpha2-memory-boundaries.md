# Alpha 2 低内存绘画、前后台切换和工程安全

接续[连续大笔触与工程写入](alpha2-export-and-ink.md)。以下为不同开发提交的合成复测，运行器为公开仓库的标准 Linux x86-64、Linux ARM64 或 Windows x64。Linux 的设备档位控制软件策略，进程地址上限包含栈、程序、映射和分配器保留区，峰值 RSS 由父进程读取。它们不能互相换算，也不能代替低内存平板实测。

## 极端地址压力下的预览交接

在 `2199a7e` 的两次独立诊断中，[8K 128 层、192 MiB 上限](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169299190) 和 [4K 48 层、224 MiB 上限](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53169299175) 各 6 轮中止 1 轮。前者有一次在未取得交接预留时申请 69,064 字节失败，没有确认调用栈。后者是 56 字节分配失败，调试复跑捕获到 `Page::freeze` 构造共享通道时进入 `rust_oom`，距地址上限约 44 KiB。不能把其他大小的失败都归给同一处。

- 在 4K 组，重新打开的 24,623 个单色块都有其他读者。抽看的 1,542 块中有 1,437 块压力上限未变，透明度数据却没有一块完全相同。继续共享未变的压力页，不能越过旧显示读者直接覆盖 A16。
- `c847084` 只在 2048 至不足 4096 px 的合适彩色笔首印积累约 10 MiB 实体页后探测一次。如果后续 4 MiB 的虚拟空间申请被拒，在整段图块边界改为保留初始笔尖和相位。第二个印记覆盖到它时仍保留两次的先后顺序。[首轮诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53171348906) 的 1,911 个首包块中 876 个按需重建，计费从 19,259 降到 10,670 KiB。第二包从 19,401 降到 10,812 KiB。这是绘画块计费，区别于进程峰值。该组与[无跟踪组](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53171347896)各 18 轮直接完成。
- `954ade5` 在 Linux 和 Android 的受限 16 位串行大笔触开始时，就由输入一侧持有一次 256 或 128 KiB 的可选匿名预留。替换写入者时保留到交接结束。预留不写入像素，失败时仍有原来的重试路径。[8K 跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53171820242) 30 轮的 90 次符合尺寸的笔触里有 84 次提前预留成功，[4K 跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53171820165) 为 90 次。两组对应的普通版分别是 [25 轮直接完成、5 轮重放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53172075405) 和 [28 轮直接完成、2 轮重放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53172076340)。
- `2ddae6f` 在地址紧张时，按当前输出瓦片实际需要的通道和压力句柄大小逐块试分配，再于同一线程释放对应试占内存后冻结。拒绝时，只有每个未投影的 16 位字、透明区 RGB、压力上限、常量浓度都匹配时才允许重建。否则整笔进入拒绝路径，当前图块不会发布半成品。[强制拒绝测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371998)包含第一个、最后一个句柄，重叠运动、停笔、仍持有前帧的读者和单色页，另有颜色相差 1 及浓度不匹配的反例。预检不能把标准库 `Arc::new` 变为原子可拒绝操作，其他线程仍可能抢到刚释放的空间。
- [同提交完整工作区](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371264)默认通过 3,027 项、忽略 180 项。[独立合成](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371351)及[局部上传](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371420)分开运行。

### 可复现的连续压力数据

在 `2ddae6f` 上，全部用 512 MiB 档、16 位、240 次/秒输入和 120 Hz 帧时钟，每轮启动新进程，顺序绘制纹理、纸面、单色位图、彩色位图、正片叠底各 33 个事件。保留所有点，校验正式像素、暂存、五次撤销与重做以及保存重开。“直接”指既未整笔重放，也未回退到暂存索引扫描，仍允许局部等价表示和分配重试。四种成功列互斥。

| 地址上限 MiB / 边长 / 层数 / 笔径 px | 构建 | 成功 | 直接 | 仅重放 | 仅扫描 | 两者 | 最大 RSS MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| 192 / 8K / 128 / 1024 | [普通](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371319) | 30/30 | 26 | 3 | 0 | 1 | 123.58 |
| 192 / 8K / 128 / 1024 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173372109) | 30/30 | 23 | 3 | 4 | 0 | 122.60 |
| 224 / 4K / 48 / 2048 | [普通](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371431) | 30/30 | 30 | 0 | 0 | 0 | 144.96 |
| 224 / 4K / 48 / 2048 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371940) | 30/30 | 30 | 0 | 0 | 0 | 146.14 |
| 256 / 8K / 128 / 2048 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371425) | 6/6 | 6 | 0 | 0 | 0 | 162.22 |
| 304 / 16K / 256 / 2048 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371342) | 6/6 | 6 | 0 | 0 | 0 | 182.89 |
| 320 / 4K 满底 / 48 / 2048 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371309) | 6/6 | 6 | 0 | 0 | 0 | 198.50 |
| 352 / 4K / 48 / 4096 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371440) | 6/6 | 6 | 0 | 0 | 0 | 248.48 |
| 384 / 8K / 128 / 4096 | [诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173371370) | 6/6 | 6 | 0 | 0 | 0 | 292.71 |

使用 `precision.yml` 的 `shallow` 或 `shallow-trace`，tier 512，scenario 2 或 3，repeat_tight 与 paced_paint 开启，tight_trials 30，build_probe normal。其余用 `shallow-extra` 的 budget、scale、dense、rgb4、huge。跟踪编译会改变地址布局。独立重复用于验证稳定性，跨运行器的毫秒数不能相减来推断优化幅度。没有发生进程中止的这些样本不能推出所有布局都不会中止。

## 暂存与撤销

[拒绝叶分配的基线](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170240164)在第 292、324、580 个记录位置丢弃了三个可用索引。现在对符合条件的已有目录先试 4 条的小叶，仍拒绝时再按原有顺序释放索引。[相同三个位置](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170582024)与[旧索引已经释放的边界](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170582046)检查隐藏通道、别名、计费、取消、原文件继续可读和回读验证。写入和扫描限制不变。[首轮合成压力](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170581979)30 轮 27 轮直接、3 轮重放，未实际触发小叶保留。后续 [8K 30 轮跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173372109) 第 14 轮在 slot 484 保住 484 条本地、别名与计费记录。另有 3 轮别名表扩容和 1 轮平面目录仍回退到扫描。

## 颜色采样与批处理

[四点并行密度对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170728431)以 `04f15de` 为基线。每个位置分别计算浮点覆盖，保留原顺序和双精度的颜色累积，零覆盖按单点规则处理。同机三次中位数，4096 px 16 位彩色笔带纸纹，裁至 1792 × 1391，四包均保留前帧。时间单位 ms。

| 架构 | 固定压力首包 | 四包固定压力 | 四包压力上升 | 四包压力下降 |
|---|---:|---:|---:|---:|
| x86-64 | 97.85 → 92.32 | 528.53 → 505.76 | 526.86 → 504.30 | 527.21 → 505.62 |
| ARM64 | 88.07 → 82.47 | 490.10 → 471.01 | 488.26 → 470.25 | 490.66 → 470.85 |

8 位和无纸面样本变化在 0.4% 内。[独立收笔](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170882059)的 8 位 x86-64 1024、4096 px 分别慢 1.7% 和 1.3%。[单色多印记位图](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53170881940)在 4096 px 16 位保留四帧并直接读取，x86-64 总耗时 1540.99 → 1522.49 ms，ARM64 为 1247.51 → 1235.52 ms。可复测 `quad-display`、`quad-lift` 和 `quad-mono`。

[跨纹素边界重新使用各点已投影坐标](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174175074)另对照 `03a7e42`。16 位纸面位图 1024、2048、4096 px 四包中位耗时合计，x86-64 分别缩短 2.0%、1.0%、0.3%，ARM64 缩短 2.8%、2.3%、1.2%。8 位 ARM64 最大尺寸纸面和无纸面分别慢 1.7%、2.2%，[独立收笔样本](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174358115)慢 2.6%。这些小差异可能受构建布局影响，不能宣称所有尺寸都更快。每次都核对输出摘要，另做透明、半字边界、逆向、跨行和混合相位逐点对照。

## 暂停和重开

- [模拟切后台后不再收到前台时钟](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174079758)。嵌入稿快照目录分配临时被拒、恢复内存额度和普通工程主路径不可写的 3 个用例，都只读到第 1 次提交，实际应读回第 2 次。现在完成其他写入后，只为仍有未落盘修订的可重试日志再给一次机会，前台 5 秒退避不变。[32 项保存回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174921665)和[11 项后台回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174921895)检查非活动子稿、排队后被降额、连续拒绝、不变的硬上限、持久 I/O 失败和停止轮询。系统在写入完成前直接杀进程仍可能丢失尚未提交的修改。
- [历史副本打开基线](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174922238)。同一份 16K × 8K、128 张有不同透明区颜色的 16 位页，12 MiB 工作额度可打开最新版，点开前一版却被拒绝。现在只给已选定的本地历史代使用可编辑的无损页，仍校验历史链、文件身份和提交头，不接管原文件。[7 项工作台和 13 项文件测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175282111)验证旧版另存、原件逐字节不变、代次缺失、取消和稠密负例。外部流、修复和普通严格 API 仍按原额度拒绝。[存储组](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175282234)和[写入中断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175282732)独立通过。
- [Windows 合成输入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174357430)同一支笔在缺少抬笔时换编号，新笔可能被旧触点占用。现在仅在已知同源单笔设备、唯一旧触点、新主接触、不同有效帧、时钟前进时，先结束旧笔，再送入新笔。未知来源、多笔、旧帧不推断新接触。[Windows 原生输入复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175282772)通过 58 项及独立 1 项。此项使用合成事件，未测硬件发生率。

## 同机对照和高分辨率复测

在每个标准运行器上用薄 LTO 构建同一工作区的前后版本，按 A B B A B A A B 启动八个进程。表内各组两边均为四轮，统计每轮五笔合计的中位数，以及各进程峰值 RSS 的中位数。画面和历史均匹配。各组的基线不同，三次对照都测到 `03a7e42`，无法把一组的差异归因于单个提交。

| 工作负载 / 基线 | 架构 | 直接完成 | 彩色首次移动 ms | 正片叠底收笔 ms | 五笔合计 ms | RSS MiB |
|---|---|---|---|---|---|---|
| [224 MiB 4K 2048 px](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173584652) / `6522163` | x86-64 | 1 → 4 | 854.2 → 137.7 | 333.5 → 350.5 | 2288.7 → 2376.6 | 131.5 → 144.3 |
| 同上 | ARM64 | 4 → 4 | 146.1 → 154.4 | 341.9 → 341.9 | 2471.2 → 2483.5 | 140.9 → 145.5 |
| [352 MiB 4K 4096 px](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173584339) / `954ade5` | x86-64 | 4 → 4 | 661.9 → 664.1 | 937.9 → 937.9 | 5477.0 → 5510.5 | 256.0 → 242.3 |
| 同上 | ARM64 | 0 → 2 | 513.0 → 521.4 | 1262.6 → 967.9 | 4971.8 → 4756.0 | 272.6 → 279.3 |
| [384 MiB 8K 4096 px](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53173891453) / `c847084` | x86-64 | 4 → 4 | 667.2 → 663.4 | 938.8 → 942.2 | 5594.9 → 5577.5 | 284.9 → 289.9 |
| 同上 | ARM64 | 0 → 2 | 579.7 → 588.0 | 712.9 → 729.6 | 4683.0 → 4718.0 | 274.7 → 275.7 |

4K 的 x86-64 组减少了三次整笔重放，首次移动快很多，五笔总时长反而上升。ARM64 的 352 MiB 组从四次整笔重放降到两次。384 MiB 组从两次整笔重放和两次扫描变为两次整笔重放。小样本不足以保证特定分配器下的重放率。复验用 `precision.yml` 的 `prefix-contact`、`pacer-handoff` 或 `tight-headers`，具体命令见各组日志中 `tools/pressure-pair.py` 的 prefix、headers、handoff 参数。早期时限不足的作业未纳入统计。

[五个内存档位的 12 笔完整回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53168572234)各 6 个新进程都能撤销和重做，保存后重开。下表是这批独立重复的结果，笔画合计包含 12 支笔，非五笔组。[另一次大画布专项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53172521936)在 512 MiB 策略下，16K、128 层、16 位、512 px 的单次峰值为 87.94 MiB，打开 301.0 ms，保存 53.6 ms，重开 311.8 ms。4 GiB 策略下 16K、256 层、16 位、4096 px 单次峰值为 537.48 MiB，打开 511.9 ms，保存 1488.3 ms，重开 589.7 ms。这些都是稀疏工程。

| 档位 MiB | 边长 / 层数 / 位深 / 笔径 px | 峰值 RSS MiB 中位 | 打开 ms | 十二笔 ms | 保存 ms | 重开 ms |
|---:|---|---:|---:|---:|---:|---:|
| 512 | 4K / 48 / 16 / 512 | 116.02 | 93.45 | 1252.60 | 162.34 | 101.32 |
| 1024 | 8K / 128 / 16 / 1024 | 162.04 | 301.00 | 3401.99 | 99.95 | 321.57 |
| 2048 | 8K / 128 / 16 / 2048 | 260.61 | 300.18 | 7167.75 | 177.89 | 347.11 |
| 3072 | 4K / 128 / 8 / 2048，两张满层 | 472.31 | 1334.41 | 9700.65 | 2947.24 | 1347.68 |
| 4096 | 8K / 128 / 16 / 4096 | 585.11 | 364.88 | 20161.40 | 435.20 | 520.54 |

## 接收编辑结果与保护嵌入稿

- 工作线程返回已构造好的候选工程时，原来的接收路径还会先复制一份当前工程再立刻覆盖。现在 19 处调用直接交给 `Editor::edit_document`，保留原有的修订校验、历史接纳和撤销重做流程。[历史和编辑单测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175539768)覆盖不变的提交、编辑冲突以及多层蒙版。
- [同一程序交替比较](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175539949)在 16K × 8K 稀疏 16 位工程上预热八次，随后各测 101 次。每次验证提交后撤销和重做，计时区间只包含编辑器接收。下表的字节只计算不再复制的层描述与名称，不计集合节点、像素页、分配器元数据。耗时是微秒量级，不能据此推断整帧收益。

| 层数 | 少复制的字节 | x86-64 中位 µs | ARM64 中位 µs | x86-64 P95 µs | ARM64 P95 µs |
|---:|---:|---|---|---|---|
| 24 | 3486 | 1.302 → 0.251 | 1.644 → 0.304 | 1.342 → 0.270 | 1.668 → 0.316 |
| 48 | 6990 | 2.424 → 0.341 | 3.116 → 0.424 | 2.473 → 0.361 | 3.160 → 0.436 |
| 128 | 18699 | 7.110 → 0.751 | 8.708 → 0.888 | 7.161 → 0.761 | 8.756 → 0.900 |
| 256 | 37515 | 12.389 → 1.362 | 16.015 → 1.688 | 12.489 → 1.422 | 16.131 → 1.716 |
| 512 | 75147 | 25.679 → 2.674 | 33.418 → 3.396 | 25.979 → 2.734 | 33.530 → 3.448 |

- [嵌入稿基线](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175068740)有六项命中未检查的快照调用。诊断在进入旧调用前主动报错，不能当作六例真实内存耗尽。现在略过没有改动的子稿，递归回写逐层检查快照、历史副本和扩容结果。自动重试只在五秒后、修订仍一致且没有新笔迹时尝试一次。再次拒绝时保留编辑内容，允许手动重试，父稿发生变化则先解决冲突。[接入后 138 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175727978)和[含连续拒绝和父稿冲突的 140 项](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175811705)分别通过。扩展字段中的标准库树形集合复制等分配仍可能不可恢复。

## 等待中的收笔

[8K 首轮跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174431094)中，单色和彩色各六次抬笔，都有四次在已有移动、写入器还未接手下一批时到达。[4K 跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174921753)两个工具都命中六次。旧路径仍需先做一次马上会被替换的非终态预览。[固定时序的旧版失败用例](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53174921723)和[修改后复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175727907)把“还没开始”和“已经开始”分开验证。

`27ec46e` 只在已有可见移动、受限串行的 16 位位图笔、笔径 1024 至不足 2048 px 等条件同时成立时，允许把确实到达的抬笔交给未启动的尾批。保留原顺序、原采样、最多 32 个移动点以及拒绝后的原路径。不等抬笔，不改变已启动的工作。[475 项输入回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175728139)和[40 项诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175728708)分别通过。

- 同样的 512 MiB 档和 192 MiB 地址上限，[8K 普通版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175728126) 30/30 成功，27 轮直接、3 轮整笔重放，最高 RSS 120.43 MiB。[8K 诊断版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175727903) 30/30 成功，25 轮直接、3 轮整笔重放、2 轮仅扫描，最高 RSS 113.88 MiB。诊断中单色与彩色分别有 28 和 24 次抬笔赶上尾批。
- [4K 诊断版](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53175727881) 6/6 直接，单色与彩色分别有 5 和 6 次合入尾批。此处的次数是自然调度下观测值。
- [同机完整五笔对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53176147129)用 `precision.yml` 的 `tight-late` 对比 `2b6eaf8` 以来的累计修改。各组 1024 px、16 位、四轮中位数。抬笔列统计软件收到最后一个事件至完成确认的用时。16K 组无稳定改善。4K ARM64 新版一轮彩色整笔重放。8K x86-64 旧版一轮单色整笔重放、新版一轮仅扫描，ARM64 旧版一轮仅扫描。

| 边长 / 层 / MiB | 架构 | 直接 | 单色抬笔 ms | 彩色抬笔 ms | 五笔 ms | RSS MiB |
|---|---|---|---|---|---|---|
| 4K / 48 / 192 | x86-64 | 4 → 4 | 232.2 → 183.7 | 470.7 → 468.7 | 1655.0 → 1603.9 | 95.3 → 91.1 |
| 4K / 48 / 192 | ARM64 | 4 → 3 | 200.3 → 192.0 | 448.8 → 436.8 | 1559.5 → 1539.2 | 86.4 → 82.8 |
| 8K / 128 / 192 | x86-64 | 3 → 3 | 244.8 → 208.7 | 475.0 → 468.6 | 1672.2 → 1633.4 | 114.8 → 100.4 |
| 8K / 128 / 192 | ARM64 | 3 → 4 | 200.3 → 192.0 | 454.3 → 427.5 | 1594.8 → 1521.2 | 97.2 → 97.5 |
| 16K / 256 / 512 | x86-64 | 4 → 4 | 246.4 → 246.4 | 462.9 → 462.9 | 1611.0 → 1610.9 | 139.3 → 134.4 |
| 16K / 256 / 512 | ARM64 | 4 → 4 | 263.2 → 259.1 | 433.8 → 433.8 | 1607.4 → 1603.2 | 132.3 → 134.8 |

## 导航窗

[原实现自对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53176711540)中，16K、256 层 16 位稀疏工程生成一张导航图的中位耗时，x86-64 为 91.42 和 91.47 ms，ARM64 为 118.35 和 118.33 ms。旧路径在相隔很远的采样点之间仍合成许多不会显示的像素。

`d38d5ad` 复用封面合成器，只读取相同采样中心所在的带区，保留未预乘 16 位颜色，再在原位置使用显示查找表。邻域效果、蒙版范围不完整或不支持的组合保留原有的逐行路径。全部工作区先于首像素申请，申请被拒可以回到逐行路径。取消独立处理。

[同一程序逐像素对照](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53176955267)用 `precision.yml` 的 `tight-navigator`，每个场景交替先后各八次，去掉第一轮取七次中位数。单位为毫秒。时间只包括导航图的 CPU 生成，未计排队、上传和屏幕呈现。两段基线来自不同运行器，表格只比较同一进程中的两种实现。

| 边长 / 层数 | x86-64 前 → 后 | ARM64 前 → 后 |
|---|---|---|
| 2K / 24 | 5.421 → 0.721 | 8.143 → 1.060 |
| 4K / 48 | 8.964 → 0.729 | 14.556 → 1.175 |
| 4K / 48 / 一张满层 | 9.803 → 1.249 | 15.404 → 1.798 |
| 8K / 128 | 24.258 → 1.402 | 40.969 → 2.293 |
| 16K / 256 | 67.911 → 3.383 | 116.632 → 3.807 |

[存储与 16 位采样](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53176955135)、[导航、显示颜色和创作工具](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53177012015)、[输入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53177445672)、[五档短时切换](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53177445693)和[工作区默认测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53177732592)均通过。此时工作区通过 3,049 项，默认忽略 182 项。
