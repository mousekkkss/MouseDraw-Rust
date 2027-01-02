# Alpha 2 · Linux 内存回收、连续绘画与工程完整性

## 第一轮与交叉复测

两种架构的 72 组受限回放都完成了五笔绘画、10 次历史切换、保存和重开。70 组直接完成，另外两组各有一次整笔重放。两次都在第 4 笔彩色位图出现，分别是 512 MiB 档 ARM64、4K × 48、16 位、2048 px 和 1 GiB 档 x86-64、8K × 128、8 位、4096 px。每个场景的三次独立回放中各出现一次。所有受限组都未触发 `memory.max`、OOM 或 OOM kill。相同程序和地址空间上限下、不加独立 cgroup 的 72 组全部直接完成。无法单凭这两次判断内核回收是重放的唯一原因。

公开的标准 Linux 运行器使用独立进程。每个场景分别交替三次对照与受限回放，不限制编译器。内核限制的对象是测试进程、驱动脚本与记在其 cgroup 下的文件缓存，外部准备的合成种子、编译器和整个操作系统不在组内。两边都设置 RLIMIT_AS、相同应用分档和相同可用内存信号。受限组额外设 `memory.swap.max=0`、`memory.max=分档` 和 `memory.high=min(进程上限+16 MiB, 分档×3/4)`，逐次读取实际设置，记录 `memory.peak`、`memory.events` 和压力停顿。仅进程虚拟地址空间超限时可能发生分配拒绝，未出现内核 OOM 不能证明从来没有分配失败。

使用 [precision.yml](../.github/workflows/precision.yml) 的 `suite=shallow`、`build_probe=kernel`，`tier` 依次选 512、1024、2048、3072、4096，`arm64` 选择架构，`scenario=all`。实际脚本为 [kernel-memory.py](../tools/kernel-memory.py)。每组纹理、纸纹、灰度、彩色、正片叠底各一笔，每笔 33 个事件，按 240 Hz 输入、120 Hz 尝试取更新，含一次内存通知。校验每笔、完整撤销重做、保存重开和独立串行像素结果。不包含屏幕呈现或实体手写笔。图层是部分填充，详见 [layered.py](../tools/layered.py)。不同提交和架构之间不作性能提速归因。

- 第一列依次是分档兼内核硬上限、进程地址空间上限、内核回收阈值，单位 MiB。
- 直接完成率和五笔累计用时按对照 → 内核限制排列。只要有整笔重放、单页重试、写入索引回退或撤销暂缓就不计直接。
- 其余数字只计受限组。RSS 是三次进程峰值中位数，组峰值是内核报告的三次最大值。触发指有 `high` 事件的组数，停顿是内核内存压力 `some.total` 差值的中位数。各耗时取中位数。

| 分档 / 地址 / 回收 | 运行器与版本 | 画布 / 层 / 位 / px | 直接完成 | RSS / 组峰值 MiB | 触发 / 停顿 ms | 五笔 ms | 打开 / 保存 / 重开 ms |
|---|---|---|---|---:|---:|---:|---:|
| 512 / 192 / 208 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53222566824) ea01ba6 | 4K / 48 / 16 / 1024 | 3/3 → 3/3 | 96.2 / 200.5 | 0 / 0.00 | 1612.6 → 1551.6 | 111.5 / 62.7 / 130.9 |
| 512 / 192 / 208 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840161) d68cb69 | 4K / 48 / 16 / 1024 | 3/3 → 3/3 | 80.5 / 191.7 | 0 / 0.00 | 1565.8 → 1564.0 | 141.8 / 109.4 / 141.1 |
| 512 / 192 / 208 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53222566824) ea01ba6 | 8K / 128 / 16 / 1024 | 3/3 → 3/3 | 118.5 / 208.7 | 3 / 2.48 | 1662.1 → 1561.7 | 299.0 / 79.0 / 341.8 |
| 512 / 192 / 208 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840161) d68cb69 | 8K / 128 / 16 / 1024 | 3/3 → 3/3 | 107.4 / 208.7 | 3 / 4.23 | 1562.1 → 1560.2 | 317.9 / 111.6 / 370.7 |
| 512 / 224 / 240 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53222566824) ea01ba6 | 4K / 48 / 16 / 2048 | 3/3 → 3/3 | 150.9 / 240.7 | 3 / 4.19 | 2723.4 → 2714.7 | 111.7 / 188.0 / 164.7 |
| 512 / 224 / 240 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840161) d68cb69 | 4K / 48 / 16 / 2048 | 3/3 → 2/3 | 131.4 / 240.7 | 3 / 11.23 | 2490.0 → 2659.9 | 118.5 / 452.9 / 181.2 |
| 512 / 256 / 272 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53222566824) ea01ba6 | 8K / 128 / 16 / 2048 | 3/3 → 3/3 | 170.2 / 272.8 | 3 / 8.09 | 2663.8 → 2615.2 | 300.1 / 216.0 / 382.0 |
| 512 / 256 / 272 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840161) d68cb69 | 8K / 128 / 16 / 2048 | 3/3 → 3/3 | 169.2 / 272.9 | 3 / 16.34 | 2481.4 → 2472.7 | 317.9 / 429.5 / 405.6 |
| 512 / 352 / 368 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53222566824) ea01ba6 | 4K / 48 / 16 / 4096 | 3/3 → 3/3 | 230.0 / 368.8 | 3 / 16.03 | 4758.2 → 4783.0 | 112.0 / 537.6 / 252.1 |
| 512 / 352 / 368 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840161) d68cb69 | 4K / 48 / 16 / 4096 | 3/3 → 3/3 | 233.9 / 372.3 | 3 / 115.57 | 4647.8 → 4648.1 | 118.7 / 1206.3 / 266.9 |
| 1024 / 320 / 336 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840103) d68cb69 | 8K / 128 / 16 / 2048 | 3/3 → 3/3 | 190.0 / 336.7 | 3 / 7.57 | 2325.6 → 2232.3 | 250.7 / 678.2 / 303.8 |
| 1024 / 320 / 336 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223828706) 1857c06 | 8K / 128 / 16 / 2048 | 3/3 → 3/3 | 189.9 / 336.7 | 3 / 12.56 | 2560.0 → 2583.9 | 315.3 / 538.3 / 486.4 |
| 1024 / 384 / 400 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840103) d68cb69 | 8K / 128 / 8 / 4096 | 3/3 → 2/3 | 316.2 / 400.7 | 3 / 24.99 | 4902.8 → 5005.8 | 232.0 / 1658.7 / 469.1 |
| 1024 / 384 / 400 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223828706) 1857c06 | 8K / 128 / 8 / 4096 | 3/3 → 3/3 | 320.5 / 406.1 | 3 / 40.27 | 6158.4 → 6275.0 | 296.9 / 2124.5 / 583.2 |
| 1024 / 460 / 476 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840103) d68cb69 | 4K / 48 / 16 / 4096 | 3/3 → 3/3 | 370.1 / 479.6 | 3 / 24.07 | 4141.4 → 4121.8 | 93.0 / 1396.1 / 194.2 |
| 1024 / 460 / 476 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223828706) 1857c06 | 4K / 48 / 16 / 4096 | 3/3 → 3/3 | 364.9 / 479.9 | 3 / 34.72 | 5101.9 → 5109.3 | 117.5 / 1485.0 / 485.3 |
| 2048 / 512 / 528 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223891191) 1857c06 | 16K / 128 / 16 / 2048 | 3/3 → 3/3 | 216.9 / 491.0 | 0 / 0.00 | 3051.4 → 2943.1 | 315.5 / 402.0 / 349.7 |
| 2048 / 512 / 528 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224839991) d68cb69 | 16K / 128 / 16 / 2048 | 3/3 → 3/3 | 199.3 / 478.1 | 0 / 0.00 | 2422.2 → 2439.2 | 327.3 / 321.6 / 370.2 |
| 2048 / 640 / 656 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223891191) 1857c06 | 16K / 128 / 16 / 4096 | 3/3 → 3/3 | 448.3 / 656.8 | 3 / 22.91 | 5943.4 → 5928.0 | 314.4 / 1231.6 / 512.7 |
| 2048 / 640 / 656 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224839991) d68cb69 | 16K / 128 / 16 / 4096 | 3/3 → 3/3 | 443.3 / 656.8 | 3 / 14.77 | 4682.7 → 4699.7 | 321.9 / 1005.4 / 478.2 |
| 3072 / 736 / 752 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840162) d68cb69 | 16K / 256 / 16 / 4096 | 3/3 → 3/3 | 479.8 / 752.7 | 3 / 14.58 | 5691.7 → 5549.1 | 600.7 / 553.1 / 808.5 |
| 3072 / 736 / 752 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223891252) 1857c06 | 16K / 256 / 16 / 4096 | 3/3 → 3/3 | 460.2 / 752.7 | 3 / 30.55 | 5358.2 → 5333.6 | 633.5 / 1005.7 / 1626.2 |
| 4096 / 864 / 880 | [x86-64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53223890701) 1857c06 | 16K / 256 / 16 / 4096 | 3/3 → 3/3 | 455.9 / 880.8 | 3 / 21.29 | 7238.1 → 7262.6 | 720.5 / 581.8 / 947.8 |
| 4096 / 864 / 880 | [ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224840233) d68cb69 | 16K / 256 / 16 / 4096 | 3/3 → 3/3 | 471.8 / 880.8 | 3 / 18.51 | 5336.9 → 5350.3 | 633.5 / 880.5 / 1723.4 |

## 同时收到低内存信号时的连续大笔

另用 `precision.yml` 的 `shallow-signal` 进行两轮覆盖检查。画布 4K、48 层、16 位，连续五笔都是 4096 px，每组 165 个输入事件。使用 `repeat_tight=true`、`scenario=all`，`workload` 取 `cross4`（彩色、正片叠底交替）、`color4`（全彩色）或 `mul4`（全正片叠底）。此处只限制单进程地址空间，未额外使用 cgroup，应用可用内存信号依次为 191、192、0、256 MiB 和分档的三分之二，0 和 256 MiB 同时报告系统告警。每种信号 6 组。

两轮各 360 组均完成逐笔像素核对、10 次撤销重做、保存及重开。可用为 0 的 72 组各有一步撤销暂缓，脚本验证拒绝后仍能在原位置恢复。其余 288 组均无暂缓。表中每个结果依次为**直接完成 / 整笔重放 / 单页重试 / 索引回退**的组数，同一组可能同时出现单页重试和另一种处理。每行都有 6 组暂缓，未归入直接完成。两轮信号、输入和校验一致，主机不同，不能当成同机耗时比较。峰值和文件操作只列复测中位数。

| 分档 / 地址 MiB | 架构 | 序列 | 首轮 | 复测及提交 | 峰值 RSS MiB | 打开 / 保存 / 重开 ms |
|---|---|---|---:|---|---:|---:|
| 512 / 352 | ARM64 | cross4 | [22 / 0 / 0 / 2](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217308987) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923515) 6f4edfd | 285.3 | 117.9 / 669.4 / 222.4 |
| 512 / 352 | x86-64 | cross4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53216877752) | [23 / 0 / 4 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923502) 6f4edfd | 285.1 | 134.1 / 299.8 / 248.6 |
| 512 / 352 | ARM64 | color4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53216785827) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923385) 6f4edfd | 286.0 | 115.8 / 638.4 / 222.4 |
| 512 / 352 | x86-64 | color4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53216618634) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923368) 6f4edfd | 284.9 | 112.2 / 299.9 / 219.3 |
| 512 / 352 | ARM64 | mul4 | [23 / 1 / 1 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217454686) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923463) 6f4edfd | 277.1 | 117.6 / 818.7 / 233.1 |
| 512 / 352 | x86-64 | mul4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217454491) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923398) 6f4edfd | 284.5 | 93.2 / 948.7 / 187.4 |
| 1024 / 460 | ARM64 | cross4 | [22 / 2 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217672278) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923421) 6f4edfd | 356.6 | 115.9 / 636.7 / 225.6 |
| 1024 / 460 | x86-64 | cross4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217672043) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53224923489) 6f4edfd | 371.8 | 117.0 / 876.5 / 222.9 |
| 1024 / 460 | ARM64 | color4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217591593) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53225131331) 6f4edfd | 354.6 | 117.4 / 700.4 / 225.2 |
| 1024 / 460 | x86-64 | color4 | [23 / 1 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217454610) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53225470817) f4eafb1 | 364.7 | 117.4 / 919.8 / 229.9 |
| 1024 / 460 | ARM64 | mul4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217790309) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53225553406) 0ec8f26 | 363.9 | 117.2 / 781.0 / 221.1 |
| 1024 / 460 | x86-64 | mul4 | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53217672168) | [24 / 0 / 0 / 0](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53225970130) 9b09435 | 378.3 | 93.0 / 925.1 / 178.5 |

首轮有 282 组直接完成、4 组整笔重放、2 组索引回退。1 次单页等待与重放重叠。复测 287 组直接完成，0 次整笔重放，0 次索引回退。另有 x86-64 512 MiB 的 4 组各等了一次单页归还，等待 105.7–187.0 ms，其中 3 组也暂缓过撤销。这里的 360 组分散在多个提交上，不能替代最终构建的回归。

## 1 GiB 档首笔显示的配对测量

`cfccd8e` 针对紧凑写入的静态彩色笔尖，在可用内存不超过总量一半、活动层至少 768 页且潜在 16 位原始平面达到可用内存一半时，提前按预算安排首段。避开历史取样和重放，不改变颜色、抬笔及插值。下表在 192 MiB 可用信号、460 MiB 进程上限下，选择 `shallow-signal` 的 `build_probe=signal-plane` 配对 `cf26d20` 与对应提交，每版 3 组。取中位数。首墨和首移指软件编辑器接收到对应结果，抬笔是从计划释放到完成提交。

| 序列 | 测量笔次 | RSS MiB | 首墨 ms | 首移 ms | 抬笔 ms | 五笔累计 ms |
|---|---|---|---|---|---|---|
| [x86-64 交替](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53220288740) | 第 5 | 392.2 → 374.8 | 134.1 → 16.7 | 271.2 → 45.9 | 1436.0 → 1492.1 | 5772.3 → 5772.1 |
| [ARM64 交替](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53220549721) | 第 5 | 396.5 → 356.5 | 250.1 → 33.4 | 613.2 → 41.8 | 1736.9 → 1609.0 | 6396.7 → 6192.3 |
| [x86-64 彩色](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53220695077) | 第 4 | 391.4 → 322.9 | 233.5 → 16.7 | 613.8 → 45.8 | 1634.5 → 1432.9 | 7898.8 → 7228.4 |
| [ARM64 彩色](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53220695084) | 第 4 | 378.8 → 316.0 | 241.8 → 16.8 | 613.0 → 46.1 | 1736.7 → 1613.3 | 8478.3 → 8019.4 |

x86-64 交替笔触首段变快，抬笔等待增加，五笔累计时间接近不变。同一运行中的 682 MiB 对照不满足新门槛，仍出现 x86-64 交替的重放次数从 1/3 增至 2/3，五笔耗时从 4945 增至 5202 ms。上方 360 组复测中同一信号的 6 次均无重放，不能排除偶发问题。
