use super::*;
use std::time::{SystemTime,UNIX_EPOCH};

macro_rules! fields{
    ($( $key:ident => $id:literal, $label:literal; )*)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        pub enum Column{$(#[serde(rename=$id)] $key,)*}
        impl Column{
            pub const ALL:&'static [Self]=&[$(Self::$key,)*];
            pub fn name(self)->&'static str{match self{$(Self::$key=>$id,)*}}
            pub fn title(self)->&'static str{match self{$(Self::$key=>$label,)*}}
        }
    };
}
fields!{
    Number=>"number","序号";Label=>"label","标签";Source=>"source","来源";Count=>"count","计数";
    Length=>"length","长度 D1";Second=>"second","长度 D2";Angle=>"angle","角度";
    Area=>"area","面积";Perimeter=>"perimeter","周长";Circularity=>"circularity","圆度";
    X=>"x","X";Y=>"y","Y";Width=>"width","宽度";Height=>"height","高度";
    Mean=>"mean","平均灰度";Median=>"median","灰度中位数";Min=>"min","最小灰度";Max=>"max","最大灰度";
    Density=>"density","积分密度";Depth=>"depth","位深";Scale=>"scale","比例";Unit=>"unit","单位";
    Factor=>"factor","像素 / 单位";File=>"file","工程";Date=>"date","测量时间";Histogram=>"histogram","直方图";
}
impl Column{
    pub fn standard()->Vec<Self>{
        use Column::*;
        vec![Number,Label,Source,Count,Length,Second,Angle,Area,Perimeter,Width,Height,Unit,Mean,File,Date]
    }
    pub fn gray(self)->bool{matches!(self,Self::Mean|Self::Median|Self::Min|Self::Max|Self::Density|Self::Histogram)}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Source{Ruler,Count,Selection,Layer}
impl Source{
    pub const ALL:[Self;4]=[Self::Ruler,Self::Count,Self::Selection,Self::Layer];
    pub fn label(self)->&'static str{match self{Self::Ruler=>"标尺",Self::Count=>"计数",Self::Selection=>"选区",Self::Layer=>"图层不透明度"}}
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Bins(#[serde(deserialize_with="store::words")]pub Vec<u64>);
pub type Histogram=[Bins;5];
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Record{
    pub id:String,pub number:u32,pub feature:u32,pub label:String,pub date:String,pub file:String,
    pub source:Source,pub scale:Scale,pub count:u64,
    #[serde(skip_serializing_if="Option::is_none")]pub histogram:Option<Arc<Histogram>>,
    #[serde(flatten)]pub values:Extras,
}
impl Record{
    pub fn valid(&self)->bool{
        self.number>0&&self.number<=1_000_000_000&&self.feature<=1_000_000_000&&self.scale.valid()&&
            valid_text(&self.label,160)&&valid_text(&self.date,80)&&valid_text(&self.file,255)&&
            self.histogram.as_ref().is_none_or(|h|h.iter().all(|v|v.0.len()<=512&&v.0.len().is_multiple_of(2)&&
                v.0.chunks_exact(2).all(|p|p[0]<=255&&p[1]<=u32::MAX as u64+1)))
    }
    pub fn histogram_name(&self)->String{format!("histogram-{}-{}.csv",self.number,self.feature)}
    pub fn numeric(&self,col:Column)->Option<f64>{
        match col{
            Column::Number=>Some(self.number as f64),Column::Count=>Some(self.count as f64),Column::Factor=>Some(self.scale.ratio().recip()),
            _=>self.values.get(col.name()).and_then(serde_json::Value::as_f64)
        }
    }
    pub fn cell(&self,col:Column,display:bool)->String{
        if let Some(v)=self.numeric(col){
            if !display{return v.to_string();}
            return if col==Column::Angle{format!("{}°",number(v))}else{number(v)};
        }
        match col{
            Column::Label=>self.label.clone(),Column::Source=>self.source.label().into(),Column::Scale=>self.scale.label(),
            Column::Unit=>self.scale.unit.clone(),Column::File=>self.file.clone(),Column::Date=>self.date.clone(),
            Column::Histogram if self.histogram.is_some()=>if display{"查看".into()}else{self.histogram_name()},
            _=>if display{"—".into()}else{String::new()},
        }
    }
    fn set(&mut self,key:Column,value:f64){
        if let Some(n)=serde_json::Number::from_f64(value){self.values.insert(key.name().into(),n.into());}
    }
    fn rect(&mut self,p:Point,size:Point){
        self.set(Column::X,p.x);self.set(Column::Y,p.y);self.set(Column::Width,size.x);self.set(Column::Height,size.y);
    }
    fn region(&mut self,metric:&Metric){
        let f=self.scale.ratio();
        self.rect(metric.origin*f,metric.size*f);
        self.set(Column::Area,metric.pixels as f64*f*f);
        self.set(Column::Perimeter,metric.perimeter as f64*f);
        self.set(Column::Circularity,metric.circularity);
        self.set(Column::Depth,metric.depth as f64);
        if let Some(gray)=metric.gray{
            self.set(Column::Mean,gray.mean);self.set(Column::Median,gray.median);
            self.set(Column::Min,gray.min as f64);self.set(Column::Max,gray.max as f64);
            self.set(Column::Density,gray.sum as f64);
            self.values.insert("grayMax".into(),serde_json::json!(if metric.depth==16{65535}else{255}));
        }
        self.histogram=metric.histogram.clone();
    }
}

impl Book{
    pub fn record(&mut self,source:Source,file:&str,details:Option<&Summary>)->Result<usize>{
        let number=self.next;
        if number>1_000_000_000{return Err(LIMIT.into());}
        let date=stamp();
        let title=file.rsplit(['\\','/']).next().unwrap_or("").chars().filter(|c|!c.is_control()).take(255).collect::<String>();
        let mut rows=Vec::new();
        let base=|feature:u32,count:u64,label:String|Record{
            id:format!("entry-{number}-{feature}"),number,feature,count,label,date:date.clone(),file:title.clone(),source,
            scale:self.scale.clone(),histogram:None,values:Extras::new()
        };
        let name=format!("测量 {number}");
        match source{
            Source::Ruler=>{
                let line=self.line.filter(|v|v.valid()).ok_or("请先在画布上拖出测量线")?;
                let data=line.read(&self.scale);
                let mut entry=base(0,if line.c.is_some(){2}else{1},name);
                entry.rect(data.position,data.delta);
                entry.set(Column::Length,data.length);entry.set(Column::Angle,data.angle);
                if let Some(length)=data.second{entry.set(Column::Second,length);}
                rows.push(entry);
            }
            Source::Count=>{
                let groups=self.groups.iter().filter(|g|g.visible&&!g.points.is_empty()).collect::<Vec<_>>();
                if groups.is_empty(){return Err("没有可见的计数标记".into());}
                if groups.len()>1{
                    rows.push(base(0,groups.iter().map(|g|g.points.len()as u64).sum(),format!("{name} · 合计")));
                }
                for (i,g) in groups.into_iter().enumerate(){rows.push(base(i as u32+1,g.points.len()as u64,g.name.clone()));}
            }
            Source::Layer|Source::Selection=>{
                let summary=details.ok_or("请先分析选区或图层")?;
                let mut total=base(0,summary.count,name.clone());total.region(&summary.total);rows.push(total);
                if summary.count>1{
                    for (i,v) in summary.features.iter().enumerate(){
                        let mut entry=base(i as u32+1,1,format!("{name} · 区域 {}",i+1));entry.region(v);rows.push(entry);
                    }
                }
            }
        }
        if rows.len()+self.log.len()>MAX_ROWS{return Err(LIMIT.into());}
        let count=rows.len();
        let mut result=self.log.as_ref().clone();
        result.extend(rows);
        if !unique(result.iter().map(|r|r.id.as_str()))||!result.iter().all(Record::valid){return Err(BAD.into());}
        if serde_json::to_vec(&result).map_err(|_|BAD)?.len()>5*MIB{return Err(LIMIT.into());}
        self.log=Arc::new(result);self.next+=1;Ok(count)
    }
}

fn instant(seconds:u64)->String{
    let mut day=seconds/86400;
    let leap=|y:u32|y.is_multiple_of(4)&&(!y.is_multiple_of(100)||y.is_multiple_of(400));
    let mut year=1970;
    while year<9999{
        let n=365+u64::from(leap(year));
        if day<n{break;}
        day-=n;year+=1;
    }
    let mut month=1;
    for n in [31,28+u64::from(leap(year)),31,30,31,30,31,31,30,31,30,31]{
        if day<n{break;}
        day-=n;month+=1;
    }
    let h=seconds/3600%24;let m=seconds/60%60;let s=seconds%60;
    format!("{year:04}-{month:02}-{:02}T{h:02}:{m:02}:{s:02}Z",day+1)
}
pub fn stamp()->String{instant(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs())}
#[cfg(test)]
#[test]
fn timestamp_handles_leap_centuries(){
    assert_eq!(instant(0),"1970-01-01T00:00:00Z");
    assert_eq!(instant(951782400),"2000-02-29T00:00:00Z");
}
