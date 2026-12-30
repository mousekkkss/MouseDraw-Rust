use super::*;
mod native;

const COMMANDS:&[(&str,&str)]=&[
    ("全部选择","all"),("取消选择","none"),("反向选区","inverse"),("重新选择","reselect"),
    ("复制图层","duplicate"),("通过拷贝的图层","viaCopy"),("通过剪切的图层","viaCut"),("删除图层","remove"),
    ("合并图层","merge"),("合并可见图层","mergeVisible"),("盖印可见图层","stamp"),("盖印所选图层","stampSelected"),("拼合图像","flatten"),
    ("选择所有图层","allLayers"),("选择上一个图层","higher"),("选择下一个图层","lower"),("选择顶层","top"),("选择底层","bottom"),
    ("前移一层","moveUp"),("后移一层","moveDown"),("置为顶层","front"),("置为底层","back"),("取消编组","ungroup"),
    ("链接或取消链接图层","link"),("选择链接图层","linked"),("创建剪贴蒙版","clip"),("释放剪贴蒙版","release"),
    ("添加蒙版","maskAdd"),("隐藏选区或全部","maskHide"),("反转蒙版","maskInvert"),("亮度转蒙版","maskLuma"),
    ("应用蒙版","maskApply"),("删除蒙版","maskDelete"),("编辑蒙版","useMask"),("编辑图层","useLayer"),
    ("剪切","cut"),("复制","copy"),("合并复制","copyAll"),("粘贴","paste"),("贴入选区","pasteInside"),("贴入选区外","pasteOutside"),
    ("填充前景色","foreground"),("填充背景色","background"),("清除","clear"),("清除图层","clearLayer"),("删除选区外部","clearOutside"),
    ("水平翻转画布","flipX"),("垂直翻转画布","flipY"),("逆时针旋转 90°","left"),("顺时针旋转 90°","right"),
    ("旋转 180°","half"),("裁剪至选区","cropSelection"),("栅格化滤镜","bake"),
];
const PRESETS:&[(&str,&str)]=&[
    ("插入暂停","stop"),("填充","fill"),("描边","stroke"),("新建图层","new"),("设置图层属性","layer"),
    ("创建组","group"),("图像或画布大小","resize"),("图层变换","transform"),("位深","depth"),
    ("区域选框","region"),("选取图层透明度","selection"),("存储选区","saveSelection"),("修改选区","modify"),
    ("移动选区","moveSelection"),("选取相似","match"),("滤镜","filter"),("自动色调","auto")
];

fn preset(kind:&str)->Value{
    match kind{
        "stop"=>json!({"kind":"stop","text":"请检查当前结果","resume":true}),
        "new"=>json!({"kind":"new","patch":{"name":"图层"},"mask":false,"below":false}),
        "layer"=>json!({"kind":"layer","patch":{"opacity":1}}),
        "group"=>json!({"kind":"group","name":"组"}),
        "resize"=>json!({"kind":"resize","width":1920,"height":1080,"mode":"fit","dpi":300,"preserveDpi":true}),
        "transform"=>json!({"kind":"transform","copy":false,"method":"auto","params":{"x":0,"y":0,"angle":0,"sx":1,"sy":1,"shear":0}}),
        "depth"=>json!({"kind":"depth","bits":16}),
        "fill"|"stroke"=>json!({"kind":kind,"color":"#ffffff","opacity":1,"blend":"source-over","width":3,"side":"center","rounded":true,"preserve":false,"layer":false}),
        "selection"=>json!({"kind":"selection","source":"layer","mode":"replace"}),
        "saveSelection"=>json!({"kind":"saveSelection","name":"选区","mode":"replace","replace":false}),
        "region"=>json!({"kind":"region","shape":"rect","points":[{"x":10,"y":10},{"x":90,"y":90}],"mode":"replace","percent":true,"feather":0,"antialias":true}),
        "modify"=>json!({"kind":"modify","mode":"expand","amount":5,"keep":false,"corner":"round"}),
        "moveSelection"=>json!({"kind":"moveSelection","x":10,"y":0}),
        "match"=>json!({"kind":"match","connected":false,"all":true,"tolerance":32}),
        "filter"=>json!({"kind":"filter","output":"pixels","chain":[{"id":"blur","values":[4],"mask":"selection","enabled":true,"opacity":1,"blend":"source-over"}]}),
        "auto"=>json!({"kind":"auto","id":"tone"}),
        _=>Value::Null,
    }
}
fn existing_name(v:&Value)->&str{v.as_str().unwrap_or("")}
pub(super) fn summary(v:&Value)->String{
    let s=|k:&str|existing_name(&v[k]);
    let n=|k:&str|v[k].as_f64().unwrap_or(0.);
    let size=|k:&str|v[k].as_array().map_or(0,Vec::len);
    match s("kind"){
        "stop"=>short(s("text"),24),
        "fill"=>format!("{}   {:.0}%",s("color"),n("opacity")*100.),
        "stroke"=>format!("{}   {:.1} px",s("color"),n("width")),
        "resize"=>format!("{:.0} × {:.0} {}",n("width"),n("height"),if s("mode")=="percent"{"%"}else{"px"}),
        "crop"=>format!("{:.0} × {:.0} px",v["rect"]["w"].as_f64().unwrap_or(0.),v["rect"]["h"].as_f64().unwrap_or(0.)),
        "scaleContent"=>format!("识别量 {:.0}%  ·  {} 条保护笔迹",v["settings"]["amount"].as_f64().unwrap_or(1.)*100.,
            v["settings"]["guard"]["marks"].as_array().map_or(0,Vec::len)),
        "matrix" if v["mesh"].is_object()=>format!("{} × {} 变形网格",v["mesh"]["columns"],v["mesh"]["rows"]),
        "matrix" if v["quad"].is_array()=>"四角透视".into(),
        "tone" if v["output"]=="adjustment"=>format!("{}  ·  {:.1}%",short(s("name"),16),n("opacity")*100.),
        "transform"=>format!("X {:.1}   Y {:.1}   {:.1}°",v["params"]["x"].as_f64().unwrap_or(0.),v["params"]["y"].as_f64().unwrap_or(0.),v["params"]["angle"].as_f64().unwrap_or(0.)),
        "filter"=>format!("{} 个效果",size("chain")),
        "layer"|"new"=>v["patch"]["name"].as_str().map(|n|short(n,20)).unwrap_or_else(||format!("{} 项属性",v["patch"].as_object().map_or(0,|p|p.len()))),
        "group"|"saveSelection"=>short(s("name"),24),
        "paint"=>format!("{} 个采样点",size("points")),
        "paintLocal"=>format!("{} 个采样点 · 本机笔刷",size("points")),
        "region"=>format!("{} 点    羽化 {:.1} px",size("points"),n("feather")),
        "modify"=>format!("{:.1} px",n("amount")),
        "moveSelection"=>format!("X {:.1}   Y {:.1}",n("x"),n("y")),
        "depth"=>format!("{:.0} 位",n("bits")),
        "command"=>COMMANDS.iter().find(|(_,id)|*id==s("id")).map_or_else(String::new,|(name,_)|(*name).to_owned()),
        _=>String::new()
    }
}

pub(in crate::actions) struct Form{new:bool,item:Step,parameterized:bool}
impl Form{
    pub(super) fn new()->Self{Self{new:true,item:Step::command("复制图层","duplicate"),parameterized:false}}
    pub(super) fn pause()->Self{Self{new:true,item:Step::new("暂停",preset("stop")),parameterized:true}}
    pub(super) fn edit(item:Step)->Self{let parameterized=item.op["kind"]!="command";Self{new:false,item,parameterized}}
    fn choose(&mut self,ui:&mut Ui){
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.parameterized,false,"常用命令");
            ui.selectable_value(&mut self.parameterized,true,"参数步骤");
        });
        let entries=if self.parameterized{PRESETS}else{COMMANDS};
        let active=if self.parameterized{existing_name(&self.item.op["kind"])}else{existing_name(&self.item.op["id"])};
        let selected=entries.iter().find(|(_,key)|*key==active);
        let mut choose=None;
        egui::ComboBox::from_id_salt("add-step").width(ui.available_width()).selected_text(selected.map_or("请选择步骤",|v|v.0)).show_ui(ui,|ui|{
            for &(label,key) in entries{
                if ui.selectable_label(key==active,label).clicked(){choose=Some((label,key));}
            }
        });
        if let Some((name,id))=choose{
            self.item=if self.parameterized{Step::new(name,preset(id))}else{Step::command(name,id)};
        }
    }
    pub(super) fn show(&mut self,a:&mut Actions,d:&mut Desk,ui:&mut Ui,ctx:&Context)->bool{
        sized(ui,ctx,428.);
        ui.heading(if self.new{"添加步骤"}else{"步骤选项"});
        ui.separator();
        egui::ScrollArea::vertical().max_height(height(ctx,176.)).show(ui,|ui|{
            if self.new{self.choose(ui);}
            ui.horizontal(|ui|{
                ui.label("名称");
                ui.add(egui::TextEdit::singleline(&mut self.item.name).char_limit(120).desired_width(ui.available_width()));
            });
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut self.item.enabled,"启用");
                if self.item.op["kind"]!="stop"{ui.checkbox(&mut self.item.ask,"运行前确认并调整");}
            });
            ui.separator();
            controls(ui,Arc::make_mut(&mut self.item.op));
            notice(ui,&a.error);
        });
        match footer(ui,if self.new{"插入"}else{"保存"}){
            Some(false)=>true,
            Some(true)=>{
                self.item.name=act::clean(&self.item.name,"步骤",120);
                if !self.item.available(){a.fail(d,"此步骤暂不支持");return false;}
                if self.new{
                    if let Err(e)=a.insert(d,self.item.clone(),a.step.map(|i|i+1)){a.fail(d,e);return false;}
                }else if let Some(index)=a.step&&let Some(step)=a.book.selected_mut().and_then(|a|a.steps.get_mut(index)){
                    *step=self.item.clone();a.dirty(d);
                }
                a.error.clear();true
            }
            None=>false
        }
    }
}

fn text(ui:&mut Ui,v:&mut Value,key:&str,label:&str){
    let mut name=existing_name(&v[key]).to_owned();
    ui.horizontal(|ui|{
        ui.label(label);
        if ui.add(egui::TextEdit::singleline(&mut name).desired_width(ui.available_width()).char_limit(120)).changed(){v[key]=name.into();}
    });
}
fn check(ui:&mut Ui,v:&mut Value,key:&str,label:&str){
    let mut yes=v[key].as_bool().unwrap_or(false);
    if ui.checkbox(&mut yes,label).changed(){v[key]=yes.into();}
}
fn number(ui:&mut Ui,v:&mut Value,key:&str,label:&str,range:std::ops::RangeInclusive<f64>){
    let mut n=v[key].as_f64().unwrap_or(0.);
    let span=range.end()-range.start();
    ui.horizontal(|ui|{
        ui.label(label);
        if ui.add(egui::DragValue::new(&mut n).speed((span/500.).clamp(0.005,1.)).range(range)).changed(){v[key]=json!(n);}
    });
}
fn choose(ui:&mut Ui,v:&mut Value,key:&str,items:&[(&str,&str)]){
    let value=existing_name(&v[key]);
    let mut next=None;
    egui::ComboBox::from_id_salt(key).selected_text(items.iter().find(|(k,_)|*k==value).map_or("选择…",|(_,name)|*name)).show_ui(ui,|ui|{
        for &(k,label) in items{if ui.selectable_label(value==k,label).clicked(){next=Some(k);}}
    });
    if let Some(next)=next{v[key]=next.into();}
}
fn opacity(ui:&mut Ui,v:&mut Value,key:&str,label:&str){
    let mut pct=v[key].as_f64().unwrap_or(1.)*100.;
    if ui.add(egui::Slider::new(&mut pct,0.0..=100.).text(label).suffix("%")).changed(){v[key]=json!(pct/100.);}
}
fn blend(ui:&mut Ui,v:&mut Value){
    use mousedraw_canvas::Blend;
    let current=Blend::from_code(existing_name(&v["blend"])).unwrap_or_default();
    egui::ComboBox::from_id_salt("mix").selected_text(current.name()).show_ui(ui,|ui|{
        for &mode in Blend::ALL{if ui.selectable_label(current==mode,mode.name()).clicked(){v["blend"]=mode.code().into();}}
    });
}
fn filter_controls(ui:&mut Ui,step:&mut Value){
    use mousedraw_filters as fx;
    let mut enabled=step["enabled"].as_bool().unwrap_or(true);
    if ui.checkbox(&mut enabled,"启用此滤镜").changed(){step["enabled"]=enabled.into();}
    if !step["native"].is_null(){native::effect(ui,&mut step["native"]);}
    else{
        let current=fx::from_key(existing_name(&step["id"]));
        egui::ComboBox::from_id_salt("filter-type").selected_text(current.map_or("选择滤镜",|d|d.name)).show_ui(ui,|ui|{
            for def in fx::catalog(){
                if ui.selectable_label(current.is_some_and(|v|v.code==def.code),format!("{}  /  {}",def.group,def.name)).clicked(){
                    step["id"]=def.key.into();
                    step["values"]=json!(def.defaults([0;3],[255;3]).values);
                }
            }
        });
        if let Some(def)=fx::from_key(existing_name(&step["id"]))&&let Some(params)=step["values"].as_array_mut(){
            for (p,v) in def.params.iter().zip(params){
                let mut n=v.as_f64().unwrap_or(p.initial);
                if ui.add(egui::Slider::new(&mut n,p.low..=p.high).text(p.label).step_by(p.quantum)).changed(){*v=json!(n);}
            }
        }
    }
    opacity(ui,step,"opacity","强度");
    blend(ui,step);
    if step["mask"].is_null()||step["mask"]=="selection"{
        let mut with_mask=step["mask"]=="selection";
        if ui.checkbox(&mut with_mask,"使用当前选区").changed(){step["mask"]=if with_mask{"selection".into()}else{Value::Null};}
    }else{ui.weak("使用录制的 16 位蒙版");}
    if !step["mask"].is_null(){
        let mut on=step["maskEnabled"].as_bool().unwrap_or(true);
        if ui.checkbox(&mut on,"启用蒙版").changed(){step["maskEnabled"]=on.into();}
    }
    if !step["depthMap"].is_null(){ui.weak("已保留深度图");}
}

fn layer_patch(ui:&mut Ui,p:&mut Value){
    if !p.is_object(){ui.weak("图层属性格式错误");return;}
    for (key,label,base) in [("name","名称",json!("图层")),("opacity","不透明度",json!(1)),("fillOpacity","填充",json!(1)),
        ("blend","混合模式",json!("source-over")),("visible","可见",json!(true)),("locked","锁定",json!(false)),
        ("alphaLock","锁定透明像素",json!(false)),("clip","剪贴蒙版",json!(false)),("maskDensity","蒙版浓度",json!(1)),
        ("maskFeather","蒙版羽化",json!(0))]{
        ui.push_id(key,|ui|{
            ui.horizontal_wrapped(|ui|{
                let mut enabled=!p[key].is_null();
                if ui.checkbox(&mut enabled,label).changed(){
                    if enabled{p[key]=base;}else if let Some(map)=p.as_object_mut(){map.remove(key);}
                }
                if enabled{
                    match key{
                        "name"=>text(ui,p,key,""),
                        "blend"=>blend(ui,p),
                        "opacity"|"fillOpacity"|"maskDensity"=>opacity(ui,p,key,""),
                        "maskFeather"=>number(ui,p,key,"px",0.0..=512.0),
                        _=>check(ui,p,key,"开启"),
                    }
                }
            });
        });
    }
}
pub(super) fn controls(ui:&mut Ui,v:&mut Value){
    let kind=existing_name(&v["kind"]).to_owned();
    match kind.as_str(){
        "stop"=>{
            let mut value=act::clean(existing_name(&v["text"]),"",640);
            if ui.add(egui::TextEdit::multiline(&mut value).desired_rows(3).desired_width(ui.available_width()).char_limit(640)).changed(){
                v["text"]=value.into();
            }
            check(ui,v,"resume","允许继续播放后续步骤");
        }
        "fill"|"stroke"=>{
            ui.horizontal_wrapped(|ui|{
                let [r,g,b,_]=tag(existing_name(&v["color"]),C::BLACK).to_array();
                let mut rgb=[r,g,b];
                ui.label("颜色");
                if ui.color_edit_button_srgb(&mut rgb).changed(){
                    let [r,g,b]=rgb;v["color"]=format!("#{r:02x}{g:02x}{b:02x}").into();v["rgba16"]=Value::Null;
                }
                blend(ui,v);
            });
            opacity(ui,v,"opacity","不透明度");
            if kind=="stroke"{
                ui.horizontal_wrapped(|ui|{
                    number(ui,v,"width","宽度",1.0..=512.);
                    choose(ui,v,"side",&[("inside","内部"),("center","居中"),("outside","外部")]);
                    check(ui,v,"rounded","圆角");
                });
            }
            check(ui,v,"layer","输出到新图层");check(ui,v,"preserve","保留透明区域");
        }
        "new"|"layer"=>{
            layer_patch(ui,&mut v["patch"]);
            if kind=="new"{check(ui,v,"mask","添加蒙版");check(ui,v,"below","放在当前层下方");}
        }
        "group"=>text(ui,v,"name","名称"),
        "selection"|"region"|"saveSelection"=>{
            choose(ui,v,"mode",&[("replace","替换"),("add","添加"),("subtract","减去"),("intersect","交集")]);
            if kind=="saveSelection"{
                if v["layerMask"]==true{ui.weak("保存至图层蒙版");}
                else{text(ui,v,"name","名称");check(ui,v,"replace","替换同名通道");}
            }
            else if kind=="region"{
                if v["shape"]!="polygon"{choose(ui,v,"shape",&[("rect","矩形"),("ellipse","椭圆")]);}
                if v["shape"]=="rect"{number(ui,v,"radius","圆角半径",0.0..=32768.);}
                check(ui,v,"percent","相对画布百分比");check(ui,v,"antialias","抗锯齿");
                number(ui,v,"feather","羽化",0.0..=512.);
                if let Some(points)=v["points"].as_array_mut()&&points.len()==2{
                    for (i,p) in points.iter_mut().enumerate().filter(|(_,p)|p.is_object()){
                        ui.push_id(i,|ui|ui.horizontal_wrapped(|ui|{
                            number(ui,p,"x","X",-65536.0..=65536.);number(ui,p,"y","Y",-65536.0..=65536.);
                        }));
                    }
                }
            }else if matches!(existing_name(&v["source"]),"layer"|"mask"|"stored"){
                choose(ui,v,"source",&[("layer","图层透明度"),("mask","图层蒙版"),("stored","存储的通道")]);
                if v["source"]=="stored"{text(ui,v,"name","通道名称");}
                check(ui,v,"inverse","反向");
            }else if v["source"]=="alpha"{ui.weak("使用录制时的选区覆盖率");}
        }
        "modify"=>{
            choose(ui,v,"mode",&[("expand","扩展"),("contract","收缩"),("smooth","平滑"),("feather","羽化"),("border","边界")]);
            number(ui,v,"amount","像素",0.1..=512.);
            check(ui,v,"keep","保持画布边界");choose(ui,v,"corner",&[("sharp","直角"),("round","圆角")]);
        }
        "moveSelection"=>{
            number(ui,v,"x","水平位移",-65536.0..=65536.);number(ui,v,"y","垂直位移",-65536.0..=65536.);
            if !v["sx"].is_null(){
                number(ui,v,"sx","宽度倍数",-320.0..=320.);number(ui,v,"sy","高度倍数",-320.0..=320.);
                number(ui,v,"angle","旋转",-360.0..=360.);
            }
        }
        "match"=>{
            number(ui,v,"tolerance","容差",0.0..=255.);
            check(ui,v,"connected","只选相邻像素");check(ui,v,"all","取样所有图层");
            if v["all"]==true{check(ui,v,"visible","包括纸张颜色");}
            if !v["diagonal"].is_null(){
                check(ui,v,"diagonal","允许对角相连");check(ui,v,"antialias","抗锯齿");
                number(ui,v,"sampleRadius","取样半径",0.0..=50.);number(ui,v,"gap","闭合间隙",0.0..=32.);
            }
        }
        "resize"=>{
            choose(ui,v,"mode",&[("scale","缩放图像"),("fit","适合图像"),("percent","百分比"),("canvas","画布大小"),("crop","裁剪")]);
            number(ui,v,"width","宽度",1.0..=65536.);number(ui,v,"height","高度",1.0..=65536.);
            if v["mode"]!="percent"||v["frame"]==true{
                check(ui,v,"preserveDpi","保留分辨率");
                if v["preserveDpi"]!=true{number(ui,v,"dpi","分辨率",1.0..=2400.);}
            }
            if v["mode"]!="crop"&&v["mode"]!="canvas"{native::interpolation(ui,v);}
        }
        "crop"=>native::canvas(ui,v),
        "scaleContent" if v["settings"].is_object()=>{
            let target_mask=v["targetMask"]==true;
            native::scaling(ui,&mut v["settings"],target_mask);
        }
        "matrix"=>{
            ui.weak(summary(v));native::interpolation(ui,v);
            if v["selectionOnly"]!=true{check(ui,v,"copy","复制并变换");}
        }
        "trim" if v["options"].is_object()=>{
            let opts=&mut v["options"];
            choose(ui,opts,"base",&[("transparent","透明像素"),("topLeft","左上像素颜色"),("bottomRight","右下像素颜色")]);
            check(ui,opts,"current","仅当前图层");number(ui,opts,"threshold","容差",0.0..=255.);
            number(ui,opts,"padding","留白",0.0..=32768.);
            if let Some(sides)=opts["sides"].as_array_mut(){
                ui.horizontal_wrapped(|ui|{
                    for (flag,key) in sides.iter_mut().zip(["上","右","下","左"]){
                        let mut on=flag.as_bool().unwrap_or(true);
                        if ui.checkbox(&mut on,key).changed(){*flag=on.into();}
                    }
                });
            }
            check(ui,v,"erase","删除裁剪区域外的像素");
        }
        "depth"=>{
            let mut bits=v["bits"].as_u64().unwrap_or(16);
            ui.horizontal(|ui|{for b in [8,16]{if ui.selectable_value(&mut bits,b,format!("{b} 位")).clicked(){v["bits"]=b.into();}}});
        }
        "transform" if v["params"].is_object()=>{
            let p=&mut v["params"];
            number(ui,p,"x","水平位移",-65536.0..=65536.);number(ui,p,"y","垂直位移",-65536.0..=65536.);
            number(ui,p,"sx","宽度倍数",-320.0..=320.);number(ui,p,"sy","高度倍数",-320.0..=320.);
            number(ui,p,"angle","角度",-360.0..=360.);number(ui,p,"shear","斜切角度",-89.5..=89.5);
            if !p["pivotX"].is_null(){
                number(ui,p,"pivotX","参考点 X",-16.0..=16.);number(ui,p,"pivotY","参考点 Y",-16.0..=16.);
            }
            native::interpolation(ui,v);
            if v["selectionOnly"]!=true{check(ui,v,"copy","复制并变换");}
        }
        "filter"=>{
            choose(ui,v,"output",&[("pixels","应用到像素"),("layer","新建图层"),("stack","添加到滤镜组"),("replace","替换滤镜组"),
                ("newStack","复制并添加滤镜"),("newStackReplace","复制并替换滤镜组")]);
            check(ui,v,"visible","使用可见图层合成结果");
            if let Some(steps)=v["chain"].as_array_mut(){
                for (i,step) in steps.iter_mut().take(mousedraw_filters::STEPS).enumerate().filter(|(_,v)|v.is_object()){
                    ui.push_id(i,|ui|{ui.separator();filter_controls(ui,step);});
                }
            }
        }
        "auto"=>choose(ui,v,"id",&[("tone","自动色调"),("color","自动颜色"),("contrast","自动对比度"),("desaturate","去色")]),
        "tone"=>{
            if v["native"].is_object(){native::adjustment(ui,&mut v["native"]);}
            opacity(ui,v,"opacity","强度");
            if v["output"]=="adjustment"{
                check(ui,v,"clip","剪贴至下方图层");
                if v["edit"]==true{ui.weak("更新当前调整图层，保留蒙版");}
                else{text(ui,v,"name","调整层名称");}
            }
            if v["edit"]!=true{check(ui,v,"selection","限制在选区内");}
        }
        "paint"|"paintLocal"=>native::paint(ui,v),
        _=>{ui.label(summary(v));}
    }
}
