use super::*;

fn corners(ui:&mut Ui,values:&mut [f64;4],linked:&mut bool){
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(linked,"联动四角");
        for (i,name) in ["左上","右上","右下","左下"].into_iter().enumerate(){
            ui.label(name);
            if ui.add(egui::DragValue::new(&mut values[i]).speed(0.4).range(0.0..=32768.).suffix(" px")).changed()&&*linked{
                *values=[values[i];4];
            }
        }
    });
}
fn star(ui:&mut Ui,sides:&mut usize,inset:&mut f64,radius:&mut f64,smooth:&mut bool){
    ui.horizontal_wrapped(|ui|{
        ui.label("边数");ui.add(egui::DragValue::new(sides).range(3..=256));
        number(ui,"内径",inset,1.,100.,"%");
        number(ui,"转角半径",radius,0.,32768.," px");
        ui.checkbox(smooth,"平滑节点");
    });
}
pub(super) fn geometry(ui:&mut Ui,g:&mut Primitive,linked:&mut bool){
    ui.horizontal_wrapped(|ui|{
        number(ui,"宽度",&mut g.w,0.1,65536.," px");
        if !matches!(g.kind,Kind::Line|Kind::Arrow){number(ui,"高度",&mut g.h,0.1,65536.," px");}
    });
    if g.kind==Kind::Rect{corners(ui,&mut g.corners,linked);}
    if g.kind==Kind::Star{star(ui,&mut g.sides,&mut g.inset,&mut g.radius,&mut g.smooth);}
    ui.horizontal_wrapped(|ui|{
        number(ui,"水平位置",&mut g.matrix.0[4],-1e6,1e6," px");
        number(ui,"垂直位置",&mut g.matrix.0[5],-1e6,1e6," px");
    });
}
pub(super) fn settings(ui:&mut Ui,p:&mut Preferences){
    ui.strong("钢笔与路径");
    ui.horizontal_wrapped(|ui|{
        choice(ui,"钢笔模式",&mut p.pen,PENS);
        choice(ui,"目标",&mut p.pen_shape,&[(false,"工作路径"),(true,"形状图层")]);
        ui.checkbox(&mut p.auto,"自动增删锚点");ui.checkbox(&mut p.rubber,"橡皮带");
    });
    ui.horizontal_wrapped(|ui|{
        color(ui,"路径颜色",&mut p.tint);
        ui.label("粗细");ui.add(egui::DragValue::new(&mut p.weight).speed(0.05).range(0.5..=5.).suffix(" px"));
        ui.checkbox(&mut p.handles,"控制点");ui.checkbox(&mut p.show_bounds,"对象边框");
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"拟合容差",&mut p.tolerance,0.01,64.," px");
        ui.checkbox(&mut p.fit_nodes,"平滑曲线");
        ui.checkbox(&mut p.magnetic,"自由钢笔吸附边缘");
    });
    if p.magnetic{
        ui.horizontal_wrapped(|ui|{
            ui.label("距离");ui.add(egui::DragValue::new(&mut p.magnet).range(1.0..=64.).suffix(" px"));
            ui.label("对比度");ui.add(egui::DragValue::new(&mut p.magnetic_contrast).range(0.0..=100.).suffix("%"));
            ui.label("频率");ui.add(egui::DragValue::new(&mut p.magnetic_frequency).range(0.0..=100.));
        });
    }
    ui.separator();ui.strong("矢量线与对象");
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut p.pressure,"压感线宽");ui.checkbox(&mut p.scale_width,"变换时缩放线宽");
        choice(ui,"框选模式",&mut p.inside,&[(false,"碰到即选"),(true,"完全框入")]);
    });
    ui.horizontal_wrapped(|ui|{
        choice(ui,"修正方式",&mut p.action,ACTIONS);
        number(ui,"作用半径",&mut p.reach,1.,2048.," px");number(ui,"捏合强度",&mut p.pinch,0.,1.,"");
        ui.checkbox(&mut p.lock_ends,"固定两端");
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"连接距离",&mut p.endpoint_distance,0.,8192.," px");number(ui,"修正量",&mut p.strength,0.1,100.,"");
    });
    ui.separator();ui.strong("形状");
    ui.horizontal_wrapped(|ui|{
        choice(ui,"形状输出",&mut p.output,&[(Destination::Layer,"形状"),(Destination::Pixels,"像素"),(Destination::Path,"路径")]);
        operations(ui,&mut p.combine,30.);
        ui.checkbox(&mut p.center,"从中心绘制");ui.checkbox(&mut p.snap,"对齐像素");
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"宽",&mut p.size[0],1.,65536.," px");number(ui,"高",&mut p.size[1],1.,65536.," px");
        ui.checkbox(&mut p.fixed,"固定大小");ui.checkbox(&mut p.ratio,"锁定比例");
    });
    corners(ui,&mut p.corners,&mut p.link);
    star(ui,&mut p.sides,&mut p.inset,&mut p.radius,&mut p.smooth);
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut p.fill,"填充");ui.checkbox(&mut p.use_foreground,"跟随前景色");
        if !p.use_foreground{color(ui,"主色",&mut p.color);}
        choice(ui,"填充类型",&mut p.paint,&[(Fill::Solid,"纯色"),(Fill::Linear,"线性渐变"),(Fill::Radial,"径向渐变"),
            (Fill::Hatch,"斜线"),(Fill::Dots,"圆点")]);
        if p.paint!=Fill::Solid{color(ui,"副色",&mut p.second);}
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"不透明度",&mut p.opacity,0.,1.,"");
        if !matches!(p.paint,Fill::Solid|Fill::Radial){number(ui,"角度",&mut p.angle,-360.,360.,"°");}
        if matches!(p.paint,Fill::Hatch|Fill::Dots){number(ui,"间距",&mut p.scale,2.,512.," px");}
        ui.checkbox(&mut p.keep_colors,"保留自定形状颜色");
    });
    ui.separator();ui.strong("描边与箭头");
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut p.stroke,"绘制描边");color(ui,"颜色",&mut p.ink);
        number(ui,"线宽",&mut p.width,0.1,2400.," px");
        choice(ui,"位置",&mut p.align,&[(Align::Inside,"内部"),(Align::Center,"居中"),(Align::Outside,"外部")]);
    });
    ui.horizontal_wrapped(|ui|{
        choice(ui,"线型",&mut p.dash,&[(Dash::Solid,"实线"),(Dash::Dash,"虚线"),(Dash::Dot,"点线")]);
        choice(ui,"端点",&mut p.cap,&[(Cap::Butt,"平头"),(Cap::Square,"方头"),(Cap::Round,"圆头")]);
        choice(ui,"连接",&mut p.join,&[(Join::Miter,"尖角"),(Join::Bevel,"斜角"),(Join::Round,"圆角")]);
    });
    if p.dash!=Dash::Solid{
        ui.horizontal_wrapped(|ui|{
            if p.dash==Dash::Dash{number(ui,"虚线长度",&mut p.length,0.1,2048.," 倍线宽");}
            number(ui,"间隙",&mut p.gap,0.1,2048.," 倍线宽");number(ui,"虚线偏移",&mut p.offset,-10000.,10000.," 倍线宽");
        });
    }
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut p.heads,"直线附带箭头");
        choice(ui,"箭头位置",&mut p.arrow.at,&[(At::Start,"起点"),(At::End,"终点"),(At::Both,"两端")]);
        choice(ui,"箭头尺寸",&mut p.arrow.unit,&[(Unit::Stroke,"线宽倍数"),(Unit::Pixel,"像素")]);
    });
    ui.horizontal_wrapped(|ui|{
        let max=if p.arrow.unit==Unit::Pixel{2400.}else{32.};
        number(ui,"长度",&mut p.arrow.length,0.1,max,"");number(ui,"宽度",&mut p.arrow.width,0.1,max,"");
        number(ui,"凹度",&mut p.arrow.concavity,-50.,50.,"%");
    });
    if ui.button("恢复默认设置").clicked(){*p=Preferences::default();}
}
