# Android 迁移与验收

以下为 0.10.19 的源码核对和迁移约束。表中的实机验证项均待在新版独立安装包上执行。

## 两条旧入口都要核对

旧版 `MainActivity` 通过 `NativeLink` 默认进入原生 `PaintActivity`，用户可切回完整 WebView 工作台。两边的工程库和暂存机制不同，原本通过复制交换 MDS。仅迁移 WebView 存储会漏掉原生草稿，仅迁移原生库也会遗漏完整工作台的数据。

| 旧版依据 | 应保留的行为 | 新版实现与验收方向 |
| --- | --- | --- |
| `InkView`、`PenDirection` | 按指针 ID 追踪笔尖。按时间顺序处理历史点与当前点。支持悬停、侧键、倒置橡皮和无缓冲派发 | 以 Java MotionEvent 为单一输入源，JNI 批量传物理坐标、时间、压感、倾斜、方位、按钮、工具及阶段。画布旋转或翻转后校正方位。垂直提笔沿用上个可信方向 |
| `InkView`、`InkStroke` | 触笔优先，默认单指平移，双指以中心缩放旋转，双指和三指轻点撤销重做。可选择手指绘画 | 同编号的独立手指流不能接管笔迹。取消标记应撤回被拒的接触。进入后台时仅提交已接收的真实笔点。预测只用于显示 |
| `InputPacing`、`PaintLanes` | 按显示器刷新率、帧压力、省电和温控调度。仅互不重叠的可写图块允许并行 | UI 线程采样，渲染线程持有 Surface 及 GPU 状态。交互时推迟缩略图、压缩等后台任务，空闲后恢复。输入队列不能因合并帧请求丢失历史点 |
| `PaintActivity`、`PaperSession`、`TileVault` | 暂停时持久化状态并请求检查点。压力下先裁剪参考图、缩略图、预览与可重建缓存 | 旋转、分屏、Surface 重建时保留文档和视图变换。销毁回调完成后禁止访问旧 Surface。GPU 状态丢失时从已确认图块恢复 |
| `Books`、`MdsFile`、`ProjectRescue` | 原生库保存 MDS、当前与前一版目录、图块、元数据、历史及恢复信息 | 按修订号与完整性选取可恢复状态，检查图块是否齐全。只向新位置导入副本。保留原始文件、未知字段、位深、文件夹、收藏、回收站及受保护版本 |
| `Gallery`、`GalleryTools`、`WorkbenchLayout` | 工程堆叠、预览、多选、缩略图手势与排序。轻绘、平板、悬浮、桌面四种布局 | 横竖屏和窄窗口逐模式验证，检查系统栏、刘海及软键盘遮挡。长按和拖放不能与捏合误触 |
| `StudioSync`、`DeskPatch`、`DeskReview` | 离线继续绘制、重连对账、冲突原稿保护、受控取回 | 同层多端按权威修订重放，验证断线、重复确认、乱序、冲突及回滚。保留本端绘画能力 |
| `NaiKeyStore`、`AiPanel`、`RatTask`、`FilterService` | 凭据本地保存，生成、滤镜和解码独立调度 | 从系统安全存储读取凭据。不得放入 MDS、同步包、日志或构建物。使用离线模拟服务检查后台生成与手绘保护 |

## 安装与数据保护

- 旧配置为 Android 8.0 起（API 26），目标 API 36，构建工具 36.0.0，JDK 17，Gradle 8.13，Android Gradle Plugin 8.11.1。旧版 `versionCode` 为 62。云端先验证 ARM64 原生库、APK 安装标识、清单、签名和压缩对齐。
- 预览包使用独立 applicationId 和独立数据目录。不得访问旧应用私有目录。跨包测试只通过系统文件选择器导入获准的副本。新工作台直接使用原生 Surface，构建输入排除旧网页包和用户资源。
- 正式覆盖须另行授权，保留 `studio.mousedraw` 标识和原签名，版本码高于实际已安装包。检查签名不符、缺少正式凭据、旧数据未保存或可恢复备份不足时停止升级。禁止卸载旧包或自动另建正式密钥。
- 同包升级前分别验证原生库与 WebView 库迁移。原生目录的索引可能比完整 MDS 新，不能只取最后一份 MDS。旧网页端若仍有尚未导出的工程，保留原数据与导出途径。确认迁移结果后仍保留旧副本。回退前先核对格式可读性和备份，禁止通过清数据降级。

## 触笔、手势与交付时序

每个 [MotionEvent](https://developer.android.com/reference/android/view/MotionEvent) 只派发一次。按历史时刻遍历有效指针，最后处理当前时刻。加入或移除触点时，先交付仍在屏幕上的笔尖位置，再处理发生变化的指针。笔尖、倒置橡皮共用一组身份，鼠标、手指各自独立。指针索引只在当前事件内有效，跨事件以设备、工具族和系统指针编号跟踪。

| 系统版本 | 笔样本的读取方式 |
| --- | --- |
| API 26–30 | Java 读取全部历史点。毫秒时间转换到微秒单位，同一时刻的位置与压力变化均保留 |
| API 31–33 | 使用 [NDK 输入接口](https://developer.android.com/ndk/reference/group/input) 读取同一个事件的原生副本，按纳秒时间转换为微秒。当前事件处理结束前释放副本 |
| API 34 及以上 | 单点与仅一个历史点的事件直接走 Java 纳秒时间接口。两个及以上历史点可用 NDK 批量读取 |

运行时检查 API 31 引入的复制和释放函数。可选符号不可用、历史超过 127 个点、时钟倒退或原生副本的当前坐标与 Java 视图不符时，整批使用原始事件重新读取。4 KiB 临时区只供 UI 线程提取一个笔指针。通过校验前没有任何笔点进入工作台。跨路径读数处于同一毫秒时，保留真实位置，时间只向前推进。Windows 和 Android 的正式笔迹计算都使用已收到的点。

对笔尖、橡皮和鼠标申请[无缓冲派发](https://developer.android.com/reference/android/view/View#requestUnbufferedDispatch%28android.view.MotionEvent%29)，手指滑动保留系统按帧采样。控件捕获的主触点同时向 egui 报告触摸阶段与按钮兼容事件。画布手势独立处理。两指操作后，最后一指离屏前不会拖走画布，再次加指可继续缩放旋转。

### 拒绝误触与恢复中断

- 按 [Android 手掌抑制说明](https://developer.android.com/develop/ui/views/touch-and-input/stylus-input/advanced-stylus-features) 处理系统取消。`FLAG_CANCELED` 只撤回被拒指针，`ACTION_CANCEL` 还清理该设备同类未列出的触点。纯手指事件即使编号相同，也无法撤回另一条手写笔输入流。
- 笔尖落下时取消手指输入，接触期间及最后一次笔事件后 140 毫秒内抑制手指落点。其后至 700 毫秒，仅在触屏明确提供两个接触轴，且长轴至少 144 dp、短轴至少 96 dp 时作为宽掌触处理。这些阈值需在真机核对。单独的压力、单轴宽度或未知大小均不能判定手掌。
- 窗口失焦、后台、画布尺寸变化和意外恢复悬停时结束已收到的笔段。若设备漏发抬笔，2.5 秒无新笔事件后再次单指按下可恢复操作。悬停点不会补画到笔段末尾。侧键按设备跟踪，独立按键和触点按钮状态分别处理。

### 从输入到显示帧

每个直通缓冲区容纳 128 个 48 字节样本。渲染线程忙碌时只合并相邻输入。键盘、窗口和文件操作将队列分段。若 [Choreographer](https://developer.android.com/reference/android/view/Choreographer) 回调先于普通消息执行，帧开始时可直接领取当前段至多四个缓冲区。其余缓冲区仍由消息队列交付。已经消费的消息不会重复提交，也不能越过尚未发生的界面操作。调用 JNI 时释放队列锁。

暂停或旧窗口失效时立即禁止其后续帧，即使对应的渲染线程消息还在排队。销毁 Surface 时，按 [SurfaceHolder.Callback](https://developer.android.com/reference/android/view/SurfaceHolder.Callback) 的约束等待渲染线程实际释放窗口。等待被中断后继续等到释放，最后恢复中断标记。窗口和前台会话均使用独立的顺序号，过期重试不能重新打开旧窗口。

进入前台或首次创建绘画窗口时，符合温控和省电条件的设备先请求 900 毫秒交互刷新率。接触、悬停和滚动时续期 350 毫秒。应用只请求系统兼容的刷新率，调度继续依据实际报告值。工作台的下次重绘期限落在一帧内时直接申请下一次同步回调，避免定时器之后再等一帧。空闲时保留事件唤醒。

### 性能面板的读数

“采样到收包”对每一个有效按下、移动和抬起样本计时，包括历史点。起点取自 MotionEvent，终点是绘画线程取走整包后、进入 JNI 前的一次 [System.nanoTime()](https://developer.android.com/reference/java/lang/System#nanoTime%28%29)。两者均使用系统单调时钟。每个样本都标记原始时间是毫秒级，还是由纳秒转换到微秒。时间先后异常只剔除该项统计，保留实际输入。没有把未来时间强记为零。

“帧时间到回调”取 [Choreographer.FrameCallback](https://developer.android.com/reference/android/view/Choreographer.FrameCallback) 给出的帧时间和回调入口的单调时间之差。该值只能反映软件调度间隔。工作台原有的落笔、移动到提交则从收到点时开始，到呈现接口返回为止。以上指标的样本单位分别为触点和帧，不能直接相加各自分位数。每项仅在内存中保留最近 512 个耗时，不记录笔迹坐标、设备标识或文件信息。屏幕发光时间还需要实体笔和独立高速相机测量。

## 分层验证

1. 在云端重放合成事件，覆盖历史样本、压力变化、抬笔零压、侧键切换、误触取消、笔指 ID 冲突、旋转、暂停及恢复。比较有效采样数、撤销次数、最终像素和持久化结果。
2. 在隔离包检查按需渲染、后台恢复、低存储、图块损坏、低内存、并发保存和 Surface 重建。分别检查已保存副本和待恢复草稿。
3. 真机另测实体手写笔与模拟回放，区分系统事件时间、首帧提交、实际呈现和光学延迟。记录实时刷新率、帧时间分位数、温控、资源占用和同步积压。云端结果仅作构建与回归证据。

## 局域网配对与相机

电脑开启共享后，在 Android 的配对界面选择扫码，把电脑上的完整二维码放入取景框。只有点击扫码才会申请相机权限。没有相机、拒绝权限、相机被占用或扫描超时都可以返回手动输入。系统网络权限用于[局域网传输](transport.md)，扫码功能本身不访问网络，不会打开网页或启动第三方应用。邀请含有本次共享的密钥，请只交给可信的协作者。

当前目标 SDK 为 36。按 [Android 局域网权限说明](https://developer.android.com/privacy-and-security/local-network-permission)，此目标版本由 INTERNET 授予局域网访问。升级到目标 SDK 37 时，需在连接或监听前另行处理 ACCESS_LOCAL_NETWORK 运行时授权和拒绝。

取景器用 [Camera2](https://developer.android.com/media/camera/camera2/camera-preview) 和 [ImageReader](https://developer.android.com/reference/android/media/ImageReader) 获取一个 YUV 流，优先选择后置镜头。在后台线程按行读取中央正方形的亮度，最多每秒识别八帧。显示端只接收缩小的灰度预览。取景窗口禁止系统截屏。扫描成功、返回、切到后台或满一分钟时停止取景并释放相机。应用不把图像、识别结果或密钥写入文件、日志和恢复状态。

仅接受桌面端生成的邀请格式，其余二维码会被忽略。传输层在连接前再次验证地址、端口和密钥。只有主动粘贴时才读取剪贴板的纯文本。复制邀请会按 [Android 敏感内容规范](https://developer.android.com/develop/ui/views/touch-and-input/copy-paste) 标记，支持该标记的系统会隐藏复制预览。系统剪贴板仍可能保留副本。

识别库为 [ZXing Core 3.5.4](https://central.sonatype.com/artifact/com.google.zxing/core/3.5.4)，采用 [Apache 2.0 许可](https://github.com/zxing/zxing/blob/zxing-3.5.4/LICENSE)。预览包在 `assets/licenses/` 随附说明及许可文本。无需 Google Play 服务。

云端单测用合成二维码覆盖旋转、反色、陌生二维码、非法地址、密钥长度和缓冲区行距。真实相机还需要分别验证首次授权、拒绝、系统返回、权限撤回、前后摄像头方向、后台释放和再次打开。测试邀请使用临时会话，不保存截图或配对文本。

## 后台进度唤醒

工作台通过 `App::set_waker` 通知渲染线程。Rust 在进程内使用一对匿名、非阻塞的 [Unix 数据报套接字](https://doc.rust-lang.org/std/os/unix/net/struct.UnixDatagram.html)，无端口、路径或对外连接。突发进度只发出一个唤醒字节。渲染线程用 [ParcelFileDescriptor.fromFd](https://developer.android.com/reference/android/os/ParcelFileDescriptor#fromFd(int)) 复制接收端句柄，通过 [MessageQueue](https://developer.android.com/reference/android/os/MessageQueue) 订阅可读事件，收到后再申请下一次屏幕同步回调。后台工作无需持有 Activity，也不必进入 Java 主线程。

暂停或销毁 Surface 时取消订阅和待显示帧。恢复窗口时重新订阅并提交首帧。工作台销毁时关闭两端，迟到的通知只持有弱引用。没有待显示内容或定时任务时，渲染线程等待事件。保留的定时更新以工作台返回的延迟为准。云端回归覆盖并发进度合并、空闲非阻塞、重复句柄可读状态和会话释放。
