# Alpha 2 · 休眠恢复与跨端交接

## 从休眠恢复后第一次自动保存

原来的工作台唤醒后会取得新的图层和蒙版对象。对象身份不同，保存线程即使遇到未改动的图层，也要重新查找及核对许多图块。现在后台先按上限解码并验证暂存记录。只有整组图块的来源和校验全部吻合，才允许把原目录的弱引用关联到恢复后的图层。主文件和恢复日志各自核对身份，文件位置从不跨文件复用。缓存共享、仍有写入、缺少证明、目标变化时继续按原规则检查。界面线程不为此展开图块。见 `1308e7b`、`c59e446`、`5fb1608`。

在公开标准 Linux x86-64 运行器上执行 `precision.yml`，使用 `suite=cycle-cost`、`trace_extra=true`，分别指定五个 `tier`。每档的四个独立进程按旧、新、新、旧排列。`tools/wake-pair.py` 固定比较 `962b5c5` 和 `818f3da`，校验负载代码相同及完整结果摘要。每进程 120 组，每组 8 笔、426 个输入样本，包含湿画、双笔尖、纸纹、涂抹、橡皮和彩色笔。每组以逐点编辑器做精度对照，自动保存后独立打开并核对修订和画面。每 12 组进行一次休眠、唤醒、撤销和重做，末尾再进行一次。每版每档有 240 个自动保存样本，其中 20 个是唤醒后下一组的第一次保存。冷热和刷新率均由回放事件驱动。

| 档位 / 上限 MiB | 工程与最大笔径 | 唤醒后首次 ms | 首次 P95 ms | 全部保存 P95 ms | 重开中位 ms | 进程峰值 MiB | 120 组耗时 s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [512 / 352](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201595192) | 2K × 24 层，8 位，256 px | 82.24 → 32.56 | 83.47 → 33.08 | 101.25 → 98.08 | 57.77 → 57.72 | 99.61 → 102.51 | 67.10 → 66.10 |
| [1024 / 512](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201595237) | 4K × 48 层，16 位，384 px | 133.37 → 22.96 | 136.40 → 24.75 | 163.07 → 158.38 | 146.86 → 145.65 | 141.25 → 139.38 | 129.51 → 125.60 |
| [2048 / 768](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201329748) | 8K × 128 层，8 位，512 px | 203.03 → 17.10 | 209.61 → 18.12 | 211.11 → 204.90 | 258.79 → 255.84 | 187.71 → 187.36 | 183.36 → 176.75 |
| [3072 / 1024](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201595137) | 8K × 128 层，16 位，768 px | 237.09 → 37.27 | 884.57 → 39.51 | 243.19 → 243.40 | 271.44 → 272.39 | 255.64 → 250.76 | 199.22 → 193.60 |
| [4096 / 1480](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201328728) | 16K × 128 层，16 位，1024 px | 304.75 → 33.80 | 905.09 → 41.62 | 308.43 → 293.66 | 366.60 → 364.54 | 276.60 → 268.01 | 271.54 → 263.67 |

各列除注明 P95 外均为中位数。P95 用有序样本中向上取整的第 95 百分位。画布为正方形，图层为合成局部图块。峰值为进程 RSS，档位为上报的总量，上限为单进程地址空间。峰值和整段时间取两个独立进程的中位数。首次保存的改善不能直接推算整段性能。512 MiB 档进程峰值增加 2.90 MiB，3072 MiB 档全部保存 P95 增加 0.21 ms。首次保存只占十二分之一，较高的首次 P95 也可能来自少数慢样本。

## 保存中断与读回

[中断测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203370994)在主文件和日志均已同步、编辑器尚未接收新日志回执时，以退出码 86 直接结束写入进程。随后由另一进程检查主文件仍为第一代内容，日志能恢复第二次修改，并核对另存副本。4K 48 层、8K 128 层、16K 256 层各运行 3 次，x86-64 与 ARM64 共 18/18 通过。这个退出点没有覆盖所有系统断电情形。

[受限内存读写交错](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203368338)另有 18/18 通过。同一组画布分别使用 352、384、460 MiB 的最紧进程上限，并另测 512 和 1024 MiB。最紧条件下的全程峰值如下。

| 画布 | 层 | 地址上限 MiB | x86-64 RSS MiB | ARM64 RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| 4K | 48 | 352 | 204.6 | 197.6 |
| 8K | 128 | 384 | 268.2 | 261.5 |
| 16K | 256 | 460 | 346.2 | 339.2 |

还覆盖了[并行日志与完整保存](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203528828)、[打开准入](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203368879)、[保存重试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203368520)和[工作台异常退出](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203368267)。用 `precision.yml` 的 `journal-crash`、`journal-pressure`、`journal-grid` 复现三组日志测试。

## 交接时控制额外内存

原先计算图块修改、提案和提交记录的长度时，会分别完整序列化，再扔掉临时副本。`2915730` 让相同的 postcard 序列化过程向带溢出检查的长度计数器输出，实际发送和校验保持原协议。[同机计量](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53202403936)选择 `precision.yml` 的 `suite=peer-sizing`。合成工程为 8K、128 层、16 位，在第一个图层生成随机图块。每个进程上限 512 MiB。每组按旧、新、新、旧、新、旧运行，比较 `83bc338` 与改动后代码。三次计长为一轮，每进程取 7 轮中位数，每版本再取 3 个进程中位数。逐项核对三种长度、严格应用结果及画面摘要。

| CPU | 图块净载荷 MiB | 生成提案 ms | 三次计长 ms | 接收验证前峰值 MiB | 全程峰值 MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| ARM64 | 1 | 2.74 → 2.26 | 0.1180 → 0.0026 | 6.9 → 5.9 | 13.3 → 13.3 |
| ARM64 | 8 | 15.61 → 12.20 | 1.0221 → 0.0100 | 36.0 → 20.2 | 36.0 → 20.3 |
| ARM64 | 24 | 46.92 → 35.63 | 26.0033 → 0.0190 | 76.7 → 52.8 | 76.7 → 52.8 |
| ARM64 | 48 | 91.93 → 70.76 | 54.3906 → 0.0320 | 149.6 → 101.6 | 149.6 → 101.7 |
| x86-64 | 1 | 2.49 → 2.03 | 0.0511 → 0.0020 | 8.1 → 7.1 | 13.2 → 13.2 |
| x86-64 | 8 | 15.51 → 11.07 | 0.4161 → 0.0070 | 37.2 → 21.5 | 37.2 → 21.5 |
| x86-64 | 24 | 43.23 → 32.05 | 31.1087 → 0.0124 | 77.9 → 53.9 | 77.9 → 53.8 |
| x86-64 | 48 | 84.76 → 62.76 | 65.2040 → 0.0194 | 150.8 → 102.8 | 150.8 → 102.8 |

生成提案时间包含编码和校验等操作。两列峰值分别来自应用前的 Linux VmHWM 和进程结束后的 wait4，采样方式不同，可能有微小差异。表中没有网络耗时，计长加速也不会改变线上实际消息的字节数。

- [首次接收](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53201936817)对真正共享的同一图块只计一次常驻内存，但另外检查接收端解码、目录、蒙版、附加通道和发送缓冲的上限。超出接收端预算仍要拒绝。只有收到最新工程确认后才移除等待原因。
- [旧版重现](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53202892079)发现待发送队列已满时，拒绝的撤销可能在重连后变成第 257 次操作。`63fdf1d` 使后台撤销和重做在队列接受后才生效，失败时保留原游标、工程和队列。[修复后回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203248598)另查正常落笔在拥塞期间仍会保留。
- [配对策略原失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53202572150)中，一端为手动，另一端的默认设置却会恢复自动同步。`d9e780e` 在初次连接与自动重连时尊重任一端的暂停选择。明确切换仍按[两端设置](collaboration.md)生效。见[状态机](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203528755)、[独立进程](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203529536)、[蒙版冲突](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203528839)和[分帧回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203247843)。
- [双向接画回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53203850873)用旋转、平移、缩放和镜像后的屏幕坐标落笔，检查目标和容易画反的对照位置、手动同步、网络中断后重连及原标签保留。发生冲突时，工作台先接收本地分支，再接受替换或处理断开。回放运行在云端工作台，不代表平板实体笔、实际 Wi-Fi 或屏幕显示时延。

## 暂停、重连与未发笔画

这些是云端合成回归。保留原有的消息格式与协议版本。旧平板没有等待设置确认的逻辑，混合版本仍应单独验证。

| 场景 | 改动与验证 |
|---|---|
| 工程回执先到，手动模式稍后才到 | [分开发送的原失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53206861593)中，电脑在点击同步之前已经提交了 1 笔。`97b2041` 先交换控制消息，等按序送达的接画能力消息，或者已发心跳的匹配应答。[修复后](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53207334683)先确认主机仍为 0 笔，再显式同步并核对完整工程。 |
| 两端画稿相同，先前的全量快照过大 | 在 8 MiB 接收预算下先用增量同步 56 加 9 张不同的图块。[强制全量同步失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53207253141)后，真实冲突会被覆盖，另一组原本可提交的笔画也被挡住。`ed6c250` 分别保存传输错误与编辑冲突，核实同一修订与摘要后再确认一次。[97 项回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53207868913)覆盖不同步内容、手动提交和重叠冲突。 |
| 离线时保留本机原稿，并选择主机版本 | [旧逻辑](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53208694498)先发送放弃序号，再丢失确认，主机一直显示接收失败。`5179de5` 只用本次连接的准确检查点解除传输提示。单一回执不能删除未送出的队列，失效票据和错误摘要不能确认最新内容。[101 项回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53209060477)还核对重复消息与原稿内容。 |
| 界面忙，24 个回信位置用尽 | [原有两项失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53208872139)分别观察到后台已实时同步而面板仍显示手动，以及手动暂停后仍显示实时。`5effcf7` 将最新约定放入可重试的状态报告。用户刚选择的模式受本地命令次序保护，提交失败的命令不占序号。[50 项连接回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53209183578)核对两种方向、下一笔、显示单位以及同步后的完整摘要。 |

另见[独立进程双向验证](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53209184565)与[两端蒙版冲突复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53208160057)。实时预览点、正式工程和用户主动请求同步的命令仍然单独处理。

## 连续撤销、挂起与另存顺序

`4eabceb` 处理在两次快速撤销之间插入一帧的情况。此时上一份历史可能已经发给暂存工作器，但回执仍未被界面采用。在 512 MiB 及以下的适用范围内，只有待释放的历史 ID 精确匹配、原有配额与策略都允许时，才接续这次写入，避免两个大平面同时驻留。写失败保留原数据，并按原规则尝试读取。夹具按 96 MiB 计费，合成页有共享，不能把它当作节省了 96 MiB 的 RSS。

- [原有两项重叠失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53216735285) → [修复后 496 项历史、格式及资源测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217249451)。覆盖撤销、重做、反向操作、取消、零余量、策略改变、旧 ID 和回收前后的弱引用。
- [原有三项旧版本落盘](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217308873) → [首轮修复 38 项保存测试通过](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217591643)。此前撤销修订 2 后按保存或另存，重开得到 2，预期为 1。现在前台请求等待先前的历史读取真正落到编辑器。旧的写入回执无法代替这个请求。
- [加入暂停与迟到路径后又复现五项失败](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53218051069) → [47 项保存测试通过](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53218936139)。在暂停时仍为屏幕上的画稿写恢复点。等待中的目标文件继续按原顺序保留，暂停期间的写泵无需等待下一次渲染。恢复后再按撤销结果写入副本或更改主路径。`c01158a` 将这些意图保留在原队列末尾，仅增加计数。仍未选定路径时若撤销读取被拒绝，之后到达的路径不再用来写旧图。主动反向取消时保留原画面。
- [510 项文件及资源回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53218936900)和[11 项后台回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53218936074)还验证换标签、迟到回调、目录无权限与同名目标。未命名工程首次自动选名时，保守避开队列中已选的同名目标。不同目录下同名也可能多跳一个自动编号。用户主动放弃未保存修改的流程保持独立。

复现用 `focus.yml` 的 `storage`、`save-retry` 和 `retirement`，以及独立的[文件替换八处中断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217591794)。同时参见[日志进程强退](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217789664)与[受限队列下的日志回放](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217881587)。这些测试只使用合成修订，不对物理介质掉电或整机被系统回收作保证。

## 独立进程和模拟器

[模拟器与主机双进程接画](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53211544120)走 Android 模拟器与同一运行器的 Linux 进程。初始传输 917,198 字节，发送累计 919,167 字节，收到 1,388 字节。断开后继续编辑到双方确认的这一轮为 233,588 µs。此值包含合成编辑，不能解释为物理 Wi-Fi 往返耗时。[独立 Windows 窗口测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53213423251)覆盖合成导入、输入、历史、重开与 PNG。[Android 强制终止复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53213992458)验证原有三笔和重新打开后追加的一笔。
