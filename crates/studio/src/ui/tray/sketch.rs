use super::*;
use Entry as E;

impl Desk {
    fn section_row(&mut self,ui:&mut Ui,heading:&str,items:&[Entry]){
        let (_,row)=ui.allocate_space(vec2(ui.available_width(),19.));
        label(ui,row.shrink2(vec2(6.,0.)),heading,12.,color(ui).text);
        self.tray_grid(ui,heading,items,4,true);
        ui.add_space(2.5);
    }
    pub(super) fn sketch_menu(&mut self,ui:&mut Ui,page:Page){
        match page{
            Page::Draw=>self.draw_grid(ui),
            Page::Edit=>self.edit_grid(ui),
            Page::More=>self.more_grid(ui),
            _=>{}
        }
    }
    fn draw_grid(&mut self,ui:&mut Ui){
        use Icon as I;
        use Symmetry as S;
        let arms=match self.shell.options.symmetry.base(){S::Radial(n)=>n,_=>6};
        self.section_row(ui,"工具",&[
            E::cmd("填充",I::PaintBucket,269),E::cmd("渐变",I::Blend,270),
            E::cmd("图案",I::Grid,346),E::cmd("文字",I::Type,267),
        ]);
        self.section_row(ui,"参考线",&[
            E::new("直尺",I::Ruler,Action::Rule(Kind::Line)),
            E::new("椭圆尺",I::Orbit,Action::Rule(Kind::Ellipse)),
            E::new("平行线",I::AlignJustify,Action::Rule(Kind::Parallel)),
            E::new("曲线尺",I::Spline,Action::Rule(Kind::Curve)),
        ]);
        self.section_row(ui,"形状",&[
            E::cmd("直线",I::Minus,339),E::cmd("矩形",I::Square,274),
            E::cmd("椭圆",I::Circle,340),E::cmd("路径",I::PenTool,288),
        ]);
        self.section_row(ui,"对称",&[
            E::new("垂直",I::FlipHorizontal2,Action::Symmetry(S::X)),
            E::new("水平",I::FlipVertical2,Action::Symmetry(S::Y)),
            E::new("径向",I::Flower,Action::Symmetry(S::Radial(arms))),
            E::new("双轴",I::Grid2X2,Action::Symmetry(S::XY)),
        ]);
        self.section_row(ui,"透视",&[
            E::new("一点",I::Triangle,Action::Rule(Kind::Perspective1)),
            E::new("两点",I::BoxSelect,Action::Rule(Kind::Perspective2)),
            E::new("三点",I::Pentagon,Action::Rule(Kind::Perspective3)),
            E::new("鱼眼",I::Globe,Action::Rule(Kind::Fisheye)),
        ]);
        self.section_row(ui,"视图",&[
            E::cmd("适应窗口",I::Maximize,209),E::cmd("翻转",I::FlipHorizontal,213),
            E::cmd("旋转",I::RotateCw,263),E::new("视图选项",I::Compass,Action::Page(Page::View)),
        ]);
        self.section_row(ui,"更多",&[
            E::cmd("吸管",I::Pipette,261),E::cmd("抓手",I::Hand,262),
            E::cmd("缩放",I::ZoomIn,266),E::new("所有工具",I::Grid,Action::Page(Page::Tools)),
        ]);
    }
    fn edit_grid(&mut self,ui:&mut Ui){
        use Icon as I;
        self.section_row(ui,"选择",&[
            E::cmd("套索",I::Lasso,272),E::cmd("矩形",I::Square,271),
            E::cmd("魔棒",I::Wand,273),E::cmd("选择笔",I::Brush,335),
            E::cmd("多边形",I::Pentagon,331),E::cmd("磁性套索",I::Waypoints,332),
            E::cmd("椭圆",I::CircleDashed,328),E::cmd("色彩范围",I::Palette,184),
        ]);
        self.section_row(ui,"变形",&[
            E::cmd("移动",I::Move,264),E::new("自由变换",I::Scaling,Action::Transform),
            E::cmd("扭曲",I::BoxSelect,48),E::cmd("变形",I::Spline,49),
        ]);
        self.section_row(ui,"编辑",&[
            E::cmd("颜色",I::Droplets,315),E::cmd("滤镜",I::ListFilter,319),
            E::cmd("曲线",I::ChartSpline,79),E::cmd("液化",I::Waves,284),
        ]);
        self.section_row(ui,"图层",&[
            E::cmd("复制",I::Copy,115),E::cmd("清除图层",I::BrushCleaning,116),
            E::cmd("图层面板",I::Layers,316),E::new("选区操作",I::Scan,Action::Page(Page::Selection)),
        ]);
        self.section_row(ui,"画布",&[
            E::cmd("裁切",I::Crop,268),E::cmd("图像大小",I::Ratio,60),
            E::cmd("拉直",I::ScanLine,64),E::cmd("画布大小",I::Image,61),
        ]);
    }
    fn more_grid(&mut self,ui:&mut Ui){
        use Icon as I;
        let c=color(ui);
        let (_,r)=ui.allocate_space(vec2(ui.available_width(),40.));
        let hit=ui.interact(r,Id::new("more-view"),Sense::click());
        if hit.hovered(){ui.painter().rect_filled(r,5.,c.hover);}
        let width=(r.width()-119.).max(0.);
        label(ui,cell(r.left()+6.,r.top(),width,r.height()),&self.projects.current.title,14.,c.text);
        end(ui,cell(r.right()-110.,r.top(),83.,r.height()),self.projects.current.status(self.editor.unsaved()),12.,c.sub);
        glyph(ui,cell(r.right()-23.,r.top(),22.,r.height()),I::ChevronRight,15.,c.sub);
        if hit.clicked(){self.tray_run(Action::Page(Page::View));}
        ui.separator();
        self.section_row(ui,"工程",&[
            E::cmd("新建",I::FilePlus2,1),E::cmd("置入",I::ImagePlus,3),E::cmd("保存",I::Save,6),E::cmd("导出",I::Download,9),
            E::new("批量导出",I::Download,Action::Export("batchExport")),E::new("历史版本",I::History,Action::Versions),
        ]);
        if self.has_embedded_source(){
            self.section_row(ui,"原件",&[
                E::new("另存原件",I::Download,Action::Export("sourceOriginal")),
                E::cmd("显影",I::SlidersHorizontal,287),
            ]);
        }
        self.section_row(ui,"工作台",&[
            E::new("参考图",I::Image,Action::Reference),E::new("素材库",I::LibraryBig,Action::Materials),
            E::cmd("NovelAI",I::Sparkles,318),E::cmd("历史记录",I::History,317),
            E::new("完整菜单",I::Ellipsis,Action::Page(Page::Actions)),
        ]);
        self.section_row(ui,"界面",&[
            E::new("切换布局",I::Tablet,Action::Layout),E::cmd("专注模式",I::Maximize2,235),
            E::cmd("局域网同步",I::FolderSync,22),E::cmd("设置",I::Settings2,23),
            E::new("工具栏复位",I::RotateCcw,Action::Reset),E::new("图层缩略图",I::Layers,Action::HistoryStrip),
            E::new("创作浮条",I::DraftingCompass,Action::Creative),
        ]);
        // A narrow header shows a single overflow button.
        if ui.ctx().screen_rect().width()-self.shell.window_width()<475.{
            self.section_row(ui,"快捷入口",&[
                E::new("绘制工具",I::DraftingCompass,Action::Page(Page::Draw)),
                E::new("编辑工具",I::Pencil,Action::Page(Page::Edit)),
                E::cmd("图层面板",I::Layers,316),
                E::new("选区工具",I::Lasso,Action::Page(Page::Selection)),
            ]);
        }
    }
}
