# Alpha 2 的连续大笔、自动保存与内存拒绝

这一页记录新增场景的中间结果。前一轮五种笔刷轮换、视口和 4K 专色工程见[之前的对照](alpha2-viewport-and-recovery.md)。以下是公开仓库的合成回放，没有测量实体笔或用户画稿。表内的进程地址上限、常驻内存、系统报告余量、工程读取预算必须分开理解。

## 同一图层上的连续笔触

`precision.yml` 选择 `shallow-extra`，启用 `repeat_tight` 和 `paced_paint`，使用 `build_probe=normal` 和 `tight_trials=6`。用 `arm64` 切换标准运行器。每个进程以 240 Hz 投递 5 笔各 33 个点，120 Hz 取可见回复，不在两笔之间等待暂存完成。在第二笔注入一次内存压力。保留 16 位、4096 px、原始采样顺序、笔距和压感。检查逐笔像素摘要、十次历史切换、保存代次和重新读取，串行参考在另一个进程算出。

- `mul4`、`color4` 和 `cross4` 采用 4K、48 层、模拟 512 MiB、进程上限 352 MiB。分别为五笔正片叠底、五笔彩色笔和从彩色笔开始交替。
- `cross8` 为 8K、128 层、模拟 512 MiB、进程上限 384 MiB，从正片叠底开始交替。
- `cross16` 为 16K、256 层、模拟 1 GiB、进程上限 460 MiB。笔序为彩色、正片叠底、正片叠底、彩色、正片叠底。

初测 `c719d3c` 共完成 34/60。各行右侧为该场景第一次完成的新一轮 6 个进程，正片叠底使用 `23bbd49`，彩色与交替组使用加上整带首印处理的后续构建。表中直接完成要求全程无笔迹重放也无索引降级。索引扫描列与重放列可能重叠。RSS 取该组六个进程中的最大值，含未完成的进程。不能用提前退出的峰值与跑完全程的峰值证明内存节省。

| CPU | workload | 完成 | 新组直接 | 新组含重放 | 其中有扫描 | 最高 RSS MiB |
|---|---|---:|---:|---:|---:|---:|
| ARM64 | mul4 | [1/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514242) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184354514) | 6 | 0 | 0 | 287.9 → 276.8 |
| x86-64 | mul4 | [0/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182515146) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184354494) | 3 | 3 | 0 | 283.1 → 285.1 |
| ARM64 | color4 | [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514218) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186301949) | 0 | 6 | 0 | 288.9 → 289.1 |
| x86-64 | color4 | [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514549) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186301341) | 0 | 6 | 0 | 284.6 → 285.2 |
| ARM64 | cross4 | [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514315) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186301395) | 0 | 6 | 0 | 288.6 → 289.5 |
| x86-64 | cross4 | [3/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514448) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186302089) | 0 | 6 | 0 | 284.1 → 285.3 |
| ARM64 | cross8 | [0/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514564) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186301452) | 0 | 6 | 0 | 318.9 → 321.7 |
| x86-64 | cross8 | [0/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514251) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186301350) | 0 | 6 | 3 | 314.1 → 317.2 |
| ARM64 | cross16 | [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514327) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187520590) | 0 | 6 | 0 | 396.9 → 398.1 |
| x86-64 | cross16 | [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53182514338) → [6/6](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187520580) | 0 | 6 | 0 | 392.3 → 393.7 |

### 失败位置和修复

1. 一次正片叠底可共享旧图和 A16 权重。旧图进暂存后，下一笔有时仍得另开整张 RGBA16 页。[小型复现](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184131416)表明最后一个独立历史读者离开后仍无法回收输入。现在仅在可独占输入且能立即取得写锁时原位计算精确结果，新旧读者看到的像素和身份保持不变。忙锁、旧预览或并行读者继续走原路径。见[图块与历史回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184354480)。
2. 已收到释放的受限画笔首次被拒时，`85a745a` 允许唯一一次完整重放等待同一个大图层的已提交暂存票据。使用弱通知，超过两秒、取消、失败和强制冲刷均放行。事件线程不等磁盘。[故障与超时回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185410453)通过。[8K 诊断](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185991177)的 6 个进程里 5 个实际等到前一笔停泊，分别等 70.65、65.54、73.15、63.74 和 62.56 ms。
3. `0bfbbd0` 在符合条件的 4096 px 彩色首印每个整带开始前检查下一带所需空间。剩余不足时，未展开的块持有精确几何、笔尖、纸纹和压力等原始数据，读取和再次覆盖时仍从未投影的 16 位寄存器计算。首印、首个重叠、第三包的多枚印记、原地抬笔、透明像素颜色与旧读者到期见[标准测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186515739)和[跟踪构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187280241)。彩色五连笔在两个架构共 12 个进程中，整笔重放从每轮 4 笔变为 1 笔。首动与收笔必须分开，单看次数会漏掉重建开销。
4. 后续[8K x86-64 跟踪](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187280155)暴露出另一个失败，5/6 完成。第 5 轮在第 4 次归档验证完 3,060 个旧块时，只有 89,074 字节的编码缓冲，申请 131,072 字节失败，释放索引后仍被拒。第五笔无法直接提交或重放。该结果单独保留。`34ddbf6` 把大平面的首个抓取缓冲提前到读取小块之前，已有足够空间时不新增，预留失败仍按原规则处理。[两项定向分配测试与存储回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53189103601)核对了容量、原证明、隐藏 RGB 和捕获结果。

### 收笔时的后台调度

[ARM64 五笔正片叠底](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187090908)的第四次归档需 808 至 870 ms，其中调度器实际让步 305 至 317 ms。计时从进入归档开始，到持久化、读回校验完成为止，不含 UI 正式停泊或最后一个读者离开。`05c3a4c` 只对至少 512 页的历史平面、保存优先级、内存紧张且没有另一项前台工作时，将部分延迟合并至 8 ms 工作窗口。原有逐块取消检查和进度通知保留。GPU 忙、热状态上升、超帧或有其他保存请求时照常让步。见[调度与存储回归](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53188539455)。

## 文件、日志与输出

### 自动保存过程中再落笔

[重叠写入试验](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186891875)在合成工作台上挡住单一的保存线程，排入旧日志，替换 128 张不同的 16 位图块，再用一笔增加最新修订。当逻辑时钟到达九秒时，第一次主文件写入必须只包含已提交的修订。两个旧回执都不能把最后一笔标成已保存。先检查新日志比主文件多一笔，再推进到第二次主文件到期。在下一次处理保存回执之前销毁工作台，分别按恢复日志和打开本机工程的方式重读，核对所有图层、蒙版、透明像素的 RGB 与笔迹。早期用例误以为前一份主文件完成时会立刻发送第二份，已单独核对两次到期和中间日志。[常规存储测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53187090858)覆盖小图。

[硬地址上限复测](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53188127980)使用 `precision.yml` 的 `journal-pressure`。4K、8K、16K 对应 48、128、256 层。活动层初始高熵页数分别为 1,024、1,152、1,152，背景含透明、带蒙版和不同压缩特征的内容。每格每架构一个新进程，18/18 一次完成。VmPeak 和 RSS 以 MiB 计，秒数含建图、改写、保存、全量核对和两次重读。系统时钟由夹具推进，真实文件操作由 FIFO 屏障同步，未真的空等两次九秒。

| 边长 | 地址限额 MiB | ARM64 VmPeak | RSS | 秒 | x86-64 VmPeak | RSS | 秒 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 4K | 1024 | 277.9 | 198.3 | 5.01 | 289.0 | 205.0 | 3.27 |
| 4K | 512 | 280.0 | 198.5 | 4.98 | 350.4 | 204.9 | 3.30 |
| 4K | 352 | 351.9 | 274.0 | 5.04 | 289.0 | 205.0 | 3.31 |
| 8K | 1024 | 403.3 | 262.3 | 8.84 | 414.4 | 269.0 | 6.12 |
| 8K | 512 | 403.3 | 262.3 | 8.82 | 414.4 | 269.0 | 6.12 |
| 8K | 384 | 341.6 | 262.3 | 8.85 | 352.7 | 268.5 | 6.14 |
| 16K | 1024 | 405.7 | 339.9 | 14.40 | 416.8 | 346.1 | 10.17 |
| 16K | 512 | 407.7 | 340.0 | 14.37 | 416.8 | 346.1 | 10.18 |
| 16K | 460 | 405.7 | 340.1 | 14.39 | 416.8 | 346.1 | 10.18 |

上表的 Linux 进程与 `layered.py` 一样使用 `MALLOC_ARENA_MAX=2`，产品不修改分配器设置。未设置分配器参数、不加上限的 16K 对照 RSS 峰值是 ARM64 的 516.82 MiB 和 x86-64 的 518.27 MiB。线程堆保留、编译布局和地址限制都能改变峰值，不能把两组之差归因于产品优化。

### 完整均匀色块网格

每个 128 × 128 图块内部是固色，网格中各块颜色互不相同。8K 的 4,096 张页和 16K 的 16,384 张页不依赖跨页去重。[旧计费规则](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185146019)在 128 和 512 MiB 编辑预算下两种架构都拒绝了相应工程，高预算 256 和 768 MiB 可开。固定开销先从预算扣除，导致校验工作上限低于完整网格所需。[新计费规则](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185991252)在两档及两个对照预算共 8/8 一次完成，并验证写时复制、改单页重开和旧版本保留。

`2ed29ad` 只对编辑入口、编码为 8 字节固色且通过完整展开摘要核验的页面补足工作上限，跳过第二次像素分类。普通页仍受原数量上限约束，驻留、目录、别名身份和总校验量都有独立限制。严格打开、外部置入、修复不获得额外额度。少 1 MiB 的完整网格仍应被拒。见[损坏、同址、异址、混合编码与取消测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53186719618)。

### 无法分配图像导出工作区

| 测试 | 之前 | `263b54d` |
|---|---|---|
| PNG 和 TIFF 低于行预算 1 字节 | [输出流已分别写入 86 和 8 字节](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184683937) | [拒绝前均写入 0 字节](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185240403) |
| 8K TIFF 分条缓冲不足 | 子进程因分配失败结束 | 返回内存错误，无残留输出 |
| 入口快照申请 8 MiB 被拒 | [子进程异常结束](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53184881868) | [可处理的错误，清除进行中状态并可继续用原画稿](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/53185239955) |

工作台先尝试获取快照，导出线程使用可失败的历史副本，PNG/TIFF 在写入头部前先检查行、条带等必要内存。足额路径继续核对 16 位透明像素内的颜色。文件被拒与写入成功分开统计。复现入口为 `focus.yml` 的 `export-strips` 和 `export-pick`。
