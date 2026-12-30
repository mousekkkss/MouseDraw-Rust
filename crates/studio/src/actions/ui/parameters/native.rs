//! Editors operate on the recorded numbers in place. Unknown fields, curves,
//! linked masks and precise source data survive changing an unrelated control.
use super::*;

fn range(ui:&mut Ui,value:&mut Value,label:&str,lo:f64,hi:f64,step:f64){
    let Some(mut v)=value.as_f64()else{return;};
    if ui.add(egui::Slider::new(&mut v,lo..=hi).step_by(step).text(label)).changed(){*value=json!(v);}
}

fn channel_curve(ui:&mut Ui,points:&mut [Value]){
    for (i,item) in points.iter_mut().take(64).enumerate().filter(|(_,p)|p.is_object()){
        ui.horizontal_wrapped(|ui|{
            ui.label(format!("#{}",i+1));
            for (s,label) in [("input","输入"),("output","输出")]{
                if let Some(n)=item[s].as_u64(){
                    let mut value=n.min(65535) as u16;
                    ui.label(label);
                    if ui.add(egui::DragValue::new(&mut value).speed(25.)).changed(){item[s]=value.into();}
                }
            }
        });
    }
}
pub(super) fn adjustment(ui:&mut Ui,v:&mut Value){
    let Some(def)=v["command"].as_u64().and_then(|c|u16::try_from(c).ok()).and_then(mousedraw_tone::definition)else{return;};
    ui.strong(def.name);
    if def.command==79{
        if let Some(curves)=v["curves"].as_array_mut(){
            for (&channel,points) in def.groups.iter().zip(curves){
                if let Some(points)=points.as_array_mut(){
                    ui.collapsing(format!("{channel}    {} 个控制点",points.len()),|ui|channel_curve(ui,points));
                }
            }
        }
    }else if !def.controls.is_empty()&&let Some(values)=v["values"].as_array_mut(){
        for (i,chunk) in values.chunks_mut(def.controls.len()).take(def.groups.len().max(1)).enumerate(){
            let draw=|ui:&mut Ui|{
                for (value,p) in chunk.iter_mut().zip(def.controls){range(ui,value,p.title,p.low,p.high,p.tick);}
            };
            if let Some(&name)=def.groups.get(i){ui.collapsing(name,draw);}else{ui.vertical(draw);}
        }
    }
    match def.command{
        80=>check(ui,v,"colorize","着色"),
        81=>check(ui,v,"preserve","保持明度"),
        82=>check(ui,v,"tint","色调"),
        88=>check(ui,v,"monochrome","单色"),
        92=>{check(ui,v,"reverse","反向");check(ui,v,"dither","仿色");}
        93=>check(ui,v,"relative","相对"),
        _=>{}
    }
}
fn develop(ui:&mut Ui,v:&mut Value){
    ui.strong("Camera Raw 显影");
    if let Some(light)=v.get_mut("light").filter(|l|l.is_object()){
        range(ui,&mut light["exposure"],"曝光",-5.,5.,0.05);
        for (k,label) in [("contrast","对比度"),("highlights","高光"),("shadows","阴影"),("whites","白色"),
            ("blacks","黑色"),("temperature","色温"),("tint","色调"),("vibrance","自然饱和度"),("saturation","饱和度"),
            ("texture","纹理"),("clarity","清晰度"),("dehaze","去除薄雾")]{
            range(ui,&mut light[k],label,-100.,100.,1.);
        }
    }
    ui.collapsing("细节与效果",|ui|{
        range(ui,&mut v["sharpen"],"锐化",0.,150.,1.);
        range(ui,&mut v["radius"],"半径",0.5,3.,0.1);
        for (k,label) in [("threshold","阈值"),("noise","降噪"),("chroma","颜色降噪"),("grain","颗粒"),("midpoint","中点")]{
            range(ui,&mut v[k],label,0.,100.,1.);
        }
        range(ui,&mut v["vignette"],"暗角",-100.,100.,1.);
    });
}
pub(super) fn effect(ui:&mut Ui,op:&mut Value){
    if !op.is_object(){return;}
    if op["Tone"].is_object(){adjustment(ui,&mut op["Tone"]);}
    else if op["Develop"].is_object(){develop(ui,&mut op["Develop"]);}
    else if op["Automatic"].is_string(){
        choose(ui,op,"Automatic",&[("Tone","自动色调"),("Color","自动颜色"),("Contrast","自动对比度"),("Desaturate","去色")]);
    }else if op["Gallery"].is_object(){
        let g=&mut op["Gallery"];
        ui.strong("模糊画廊");
        check(ui,g,"bokeh","光圈散景");check(ui,g,"noise","添加杂色");
        range(ui,&mut g["light"],"散景亮度",0.,100.,1.);
        range(ui,&mut g["color"],"散景颜色",0.,100.,1.);
    }else if !op["Liquify"].is_null(){ui.weak("使用录制的液化网格");}
    else if !op["Matting"].is_null(){ui.weak("使用录制的修边参数");}
    else{ui.weak("保留完整专业滤镜参数");}
}

pub(super) fn interpolation(ui:&mut Ui,v:&mut Value){
    ui.horizontal_wrapped(|ui|{
        ui.label("插值");
        choose(ui,v,"method",&[("pixel","邻近"),("linear","双线性"),("cubic","双三次"),("lanczos","Lanczos 3"),("area","区域平均")]);
    });
}
pub(super) fn canvas(ui:&mut Ui,v:&mut Value){
    let mode=existing_name(&v["mode"]).to_string();
    if mode=="perspective"{
        if let Some(points)=v["quad"].as_array_mut().filter(|a|a.len()==4){
            for (i,p) in points.iter_mut().enumerate().filter(|(_,p)|p.is_object()){
                ui.horizontal_wrapped(|ui|{
                    ui.label(["左上","右上","右下","左下"][i]);
                    number(ui,p,"x","X",-262144.0..=262144.);
                    number(ui,p,"y","Y",-262144.0..=262144.);
                });
            }
        }
    }else if v["rect"].is_object(){
        let anchor=mode=="canvas"&&!v["anchor"].is_null();
        let relative=anchor&&v["relative"]==true;
        let r=&mut v["rect"];
        if anchor{ui.weak(if relative{"相对当前画布的增量"}else{"保留录制的定位点"});}
        else{
            number(ui,r,"x","左",-262144.0..=262144.);
            number(ui,r,"y","上",-262144.0..=262144.);
        }
        let min=if relative{-65536.}else{1.};
        number(ui,r,"w","宽度",min..=65536.);
        number(ui,r,"h","高度",min..=65536.);
        if mode!="canvas"{number(ui,v,"angle","角度",-180.0..=180.);}
    }
    if let Some(size)=v["size"].as_array_mut().filter(|a|a.len()==2){
        ui.horizontal_wrapped(|ui|{
            for (label,item) in ["输出宽度","高度"].into_iter().zip(size){
                let mut n=item.as_f64().unwrap_or(1.) as u32;
                ui.label(label);
                if ui.add(egui::DragValue::new(&mut n).range(1..=65536)).changed(){*item=n.into();}
            }
        });
    }
    choose(ui,v,"background",&[("transparent","透明"),("white","白色"),("black","黑色"),("fg","前景色"),("bg","背景色"),("custom","自定颜色")]);
    if v["background"]=="custom"{
        let color:Option<[u16;4]>=serde_json::from_value(v["rgba16"].clone()).ok();
        let [r,g,b,_]=mousedraw_canvas::rgba8(color.unwrap_or([65535;4]));
        let mut rgb=[r,g,b];
        if ui.color_edit_button_srgb(&mut rgb).changed()||color.is_none(){v["rgba16"]=json!(rgba16([rgb[0],rgb[1],rgb[2],255]));}
    }
    number(ui,v,"dpi","分辨率",1.0..=2400.);
    if mode!="canvas"{interpolation(ui,v);}
    check(ui,v,"erase","删除裁剪区域外的像素");
}
pub(super) fn scaling(ui:&mut Ui,q:&mut Value,target_mask:bool){
    if !q.is_object(){return;}
    if let Some(t)=q.get_mut("target").filter(|t|t.is_object()){
        number(ui,t,"w","目标宽度",1.0..=32768.);number(ui,t,"h","目标高度",1.0..=32768.);
        number(ui,t,"x","目标左边",-65536.0..=65536.);number(ui,t,"y","目标上边",-65536.0..=65536.);
    }
    opacity(ui,q,"amount","内容识别");
    choose(ui,q,"quality",&[("Quick","快速"),("Normal","标准"),("Fine","精细")]);
    choose(ui,q,"kernel",&[("Nearest","邻近"),("Linear","双线性"),("Cubic","双三次"),("Lanczos","Lanczos 3"),("Area","区域平均")]);
    if q["guard"].is_object(){
        let g=&mut q["guard"];
        if g["source"]!="None"{check(ui,g,"inverted","反向保护");}
        if !target_mask{check(ui,g,"skin","保护肤色");}
        if let Some(marks)=g["marks"].as_array().filter(|a|!a.is_empty()){ui.weak(format!("{} 条手绘保护笔迹",marks.len()));}
    }
    if !target_mask{
        check(ui,q,"copy","保留原层并缩放副本");
        if q["scope"]!="Selection"{check(ui,q,"linked_masks","同时缩放链接蒙版");}
        check(ui,q,"save_channel","另存保护通道");
    }
}

pub(super) fn paint(ui:&mut Ui,v:&mut Value){
    ui.weak(summary(v));
    if v["kind"]=="paintLocal" {
        ui.weak("回放需要本机已有的原笔刷。动作文件不包含笔尖或纹理图像。");
    }
    check(ui,v,"relative","随画布缩放笔迹");
    let native=v["native"]["brush"].is_object();
    let source=if native{"native"}else{"style"};
    if !v[source]["brush"].is_object(){return;}
    let b=&mut v[source]["brush"];
    number(ui,b,"size","直径",0.0625..=4096.);
    for (name,key) in [("不透明度","opacity"),("流量","flow"),("硬度","hardness")]{opacity(ui,b,key,name);}
    number(ui,b,"spacing","间距",0.01..=10.);
    if native{check(ui,b,"pressure_size","压感大小");check(ui,b,"pressure_opacity","压感不透明度");}
    else{check(ui,b,"pressureSize","压感大小");check(ui,b,"pressureOpacity","压感不透明度");}
}
