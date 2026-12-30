# 专业工具联测

## 可回退版本

|版本|云端证据|适用范围|
|---|---|---|
|[stage-7a-tools](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-7a-tools)|[666 项测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52598823666) · [双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52599462480) · [预览构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52599960961)|选区、图层合并、路径、文字、交互式变换、调整和滤镜，分层格式读写|
|[stage-7b-guides](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-7b-guides)|[756 项测试与 60 张合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52603677595) · [双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52604387771)|在前批之上增加智能对象、尺规、双指变换、裁剪、尺寸、分色和校样。含测量和图框数据内核。画面检查发现尺规面板需要补入实际文档预览，后续批次修正|
|[stage-7c-history](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-7c-history)|[819 项测试](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52607745321) · [双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52607747875) · [预览构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52608352360)|历史状态与参考源、图层复合、测量、修饰和液化工作台，尺规预览和多对象对齐修正。后续画板、动作和消失点需更高版本|
|[stage-7d-workspace](https://github.com/mousekkkss/MouseDraw-Rust/tree/stage-7d-workspace)|[1,222 项测试与 105 张合成画面](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659341154) · [双端检查](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659343814) · [双端预览构建](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659948379)|专业工具、画板与图框、动作、消失点、图案与渐变、多栏布局、笔刷采样及输入法修订。AI 工作台另见后续批次。|

第四批预览构建在 Actions 的有效期内提供 [Windows x64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659948379/artifacts/18202899810) 与 [Android ARM64](https://github.com/mousekkkss/MouseDraw-Rust/actions/runs/52659948379/artifacts/18203092115)。独立应用标识供隔离试用，Windows 无正式签名，Android 使用单次构建密钥。建议先将预览工程另存到设备公共文件夹，避免清除应用数据时丢失。不能保证不同批次的 Android 预览包能直接覆盖。稳定版和正式签名未改动。

## 第四批工作台

- [渐变和填充](gradient.md)、[图案库与图章](patterns.md)、[油漆桶](bucket.md)、[图层样式](styles.md)共用工程内的真实参数、原图与选区。第三方格式单独记录能交换的类型和精度限制。
- 桌面右侧由颜色、渐变、图案、色板组成第一组，调整、库、信息、属性组成第二组，图层、通道、路径组成第三组。支持分组记忆、折叠、最大化、拖离停靠区和 F7 切回图层。平板和轻绘使用各自的图层工具条。
- 图层独立编辑淡化其他图层，初始淡化量为 68%。开关随当前工程标签生效，淡化百分比随设备保存。Esc 可退出。独立编辑另走有预算的显示投影，不写入画稿、取色、同步、保存、导出或历史。隔离图层 C183 只过滤列表。
- 多选图层复制、移动与删除按一条历史记录提交。派生图层与组成员共享未改动的像素页，移动检查位置锁定，删除检查组内成员。清除文字、形状、智能对象和填充前先确认，工程发生变化时放弃旧请求。
- 图层栏可以按像素、调整和渐变、文字、形状、智能对象、图层效果、蒙版七类查找，并可同时指定名称与 11 种颜色标记。搜索范围包括折叠组的子图层，不改变目录的展开状态。多选时，混合与透明度、填充、颜色标记、透明像素锁定、图像像素锁定和位置锁定以一次操作作用于所选行。排列时保留各自所属组。
- [笔触响应](ink-response.md)和[Windows 输入](windows.md)分别记录手感映射和采样时序。合成输入与系统队列计时不代表最终屏幕延迟。
- [CPU 算法对照](cpu.md)分列 x86_64 和 ARM64 标准主机数据、精度前提以及没有进入正式路径的试验。常规 GPU 路径与姿势变化时的临时显示级分开检查。

- 桌面工具栏按宽度排成一至五列。选项栏调高后可换行，竖屏可在画布下方放置面板。拖动过程中的值只用于显示，放开后记忆，取消或转屏回到已保存值。双击和 Home 还原，方向键每次调一个单位，按住 Shift 每次调十个单位。
- 素材库、笔刷、滤镜、类型预览、图层复合和渐变控件按同一目标、时间和距离判定双击。窗口失焦、右键和不同控件的点击都会中断双击。合成截图将测试素材库和各自的分类簿隔离，直接建立停靠状态以避免触发浏览器关闭时的保存。

## 联测范围

- [命令台账](commands.tsv)逐项记录可调用性。程序自动验证注册编号、默认快捷键及实际分发分支。接入状态不能替代逐项操作验收。动画与漫画专用编辑只保留旧稿可见外观。
- [选择与通道](selection.md)、[矢量和路径](paths.md)、[排版](typography.md)、[智能对象](smart.md)、[尺规](guides.md)、[测量](measure.md)、[效果](filters.md)和[分层交换](interchange.md)各自列出编辑模型与限制。
- [历史](history.md)、[修饰](retouch.md)、[动作](actions.md)及[内容识别缩放](scaling.md)另有说明。画板、切片和图框工具共用可撤销的区域编辑页。图框可预览实际蒙版、旋转和控制内容映射，切片与画板可分区导出。
- 图像变换按文档坐标计算。输入逆转视图镜像、旋转与缩放，再进入控制点和变换矩阵。第一次指针按下可能早于像素边界扫描完成，必须保留手势起止位置。双指变换结束后仅把新的单指平移距离对齐整数网格，保留已经确定的小数锚点。两个抬手顺序和非所有者取消事件都有回归测试。
- 交互网格提供低延迟画面，静止后后台重算高精度预览。正式像素仍从未缩减精度的来源映射。低透明度、剪贴、组混合和选区边缘在快速预览时仍需与最终画面对照。局部变换不可静默破坏可编辑文字、路径或智能对象。
- 裁剪、画布大小、图像大小、透视、拉直和修边共用可撤销的编辑页。确认后只发布一个工程操作。保留源稿时允许恢复，几何变化同步映射选区、蒙版、文字、矢量、智能对象、尺规和标记。
- ICC 回归在六个内置空间上检查标签对齐、导入回读和指定配置时原像素不变。PSD 与 PSB 另用独立解码器验证合成的 16 位数据。测试不包含个人工程、字体、笔刷或设备截图。
- 云端 GPU 检查使用软件 Vulkan。页面结构、取色行为、指针事件和像素读回只覆盖内部可观测指标。真实 Windows Ink、S Pen、不同刷新率、帧回扫与压力场景另列于[性能记录](performance.md)。原版界面逐像素还原程度、主观笔感、长时间稳定性和设备功耗仍需真机验收。
