# 导入旧版设备偏好

工作台设置中的「导入旧版设备设置…」只读取手动选择的 JSON 文件。打开文件后，先查看各组将应用的值，取消不需要的勾选，再选择「应用所选设置」。取消或校验失败不会写入设置。导入不会修改正在编辑的作品。

0.10.19 分别在本机保存这些键值，没有统一的设备设置导出文件。如果已有单独整理的偏好，用下面的格式准备 UTF-8 JSON 即可。文件最多 128 KiB，允许 UTF-8 BOM。示例使用合成数据。

```json
{
  "md:layout": "pad",
  "canvasLook": "pearl",
  "sliderSide": "right",
  "floatPos": {"x": 1, "y": 0.5},
  "padFooter": true,
  "padLayerStrip": false,
  "pinned": true,
  "reduced": true,
  "tapUndo": false,
  "tapRedo": true,
  "quickPick": true,
  "tapFocus": false,
  "penCalibration": {"floor": 0.05, "peak": 0.9, "exponent": 1.15, "side": "erase"},
  "drawingPerformance": {"brushCursor": true, "hover": true, "predict": false},
  "tools": {"penOnly": false, "fg": "#2266AA", "bg": "#FAF3D6"},
  "autosave": 850,
  "canvasPresets": [["练习横幅", 2970, 2100, 300]]
}
```

## 只读这些字段

顶层白名单如下。顶层键可以保留旧版的 `md:` 前缀，也可以省略，二者同时出现视为重复。值使用实际 JSON 类型。省略字段会保留相应的现有偏好。未列出的字段、重复定义、空值、不合范围的值及无法映射的选项会让整份导入停止。

| 预览组 | 键 | 值与映射 |
| --- | --- | --- |
| 外观与布局 | `layout` | `desktop` 桌面、`pad` 平板、`float` 悬浮、`sketch` 轻绘。切换布局会像手动切换一样调整工作台面板 |
| 外观与布局 | `theme`、`canvasLook`、`libraryLook` | `pearl` 浅色或 `dark` 深色。工程库和画布当前共用主题，给出多项时请保持一致。旧版的 `system` 需改为明确的主题 |
| 外观与布局 | `sliderSide` | `left` 或 `right`，重置悬浮工具条到相应一侧 |
| 外观与布局 | `floatPos` | 对象，包含 `x`、`y` 两个 0 至 1 的相对坐标，同时提供滑杆位置时以该坐标定位悬浮工具条 |
| 外观与布局 | `padFooter`、`padLayerStrip`、`desktopDockCollapsed`、`pinned`、`reduced` | 布尔值，分别设置显示底部工具栏、显示图层缩略条、折叠右栏、固定面板、减少动效 |
| 手势 | `tapUndo`、`tapRedo`、`quickPick`、`tapFocus` | 布尔值，分别设置双指撤销、三指重做、长按取色、四指专注 |
| 笔压、侧键与笔尖 | `penCalibration` | 必须包含四项。起点 `floor` 在 0 至 0.4，终点 `peak` 高于起点至少 0.1 且至多 1，指数 `exponent` 在 0.3 至 3。侧键 `side` 可取 `pick`、`erase`、`smudge`、`undo`、`recent`、`ignore`，依次为取色、橡皮、涂抹、撤销、最近使用、禁用 |
| 笔压、侧键与笔尖 | `drawingPerformance` | 仅接受布尔字段 `brushCursor`、`hover`、`predict`、`leftHand`。前三项控制笔刷光标、悬停笔尖、短距预测。左手布局放在外观组，启用时滑杆靠右，需要与 `sliderSide` 一致 |
| 绘画与颜色 | `tools` | 仅接受 `penOnly`、`fg`、`bg`。布尔值 `penOnly` 为假时允许手指绘画。前景和背景色均为 `#RRGGBB` |
| 自动保存 | `autosave` | 250 至 3000 的整数，单位为毫秒 |
| 新建画布预设 | `canvasPresets` | 1 至 512 组 `[名称, 宽, 高, dpi]`。选择该组会替换本机自定义尺寸，内置尺寸保持不变 |

自定义画布的宽和高均为 1 至 16384 的整数，面积最多 67108864 像素，分辨率为 1 至 2400 的整数。名称长度不超过 40 个 UTF-16 单元，忽略大小写后不得重复。请使用简短的文字、数字、空格、连字符、下划线、乘号或括号，首尾不要留空格。连续西文数字字母最多 16 字符，不使用 `sk-` 前缀。

## 本机隔离

请勿提供私有数据库、项目目录、完整的浏览器存储或工作台自身的偏好文件。导入器不扫描旧应用的目录，不处理密钥、网址、个人路径、笔刷和素材，不连接外部服务。若要迁移颜色或手指绘画方式，仅从旧工具选项中取出上表列出的三个字段。其他偏好组也遵循相同的白名单规则。

选择时的预览保留已校验的设置值。应用时无需重新读文件。当前笔画或快速蒙版尚未结束时，先完成这次编辑再应用偏好。
