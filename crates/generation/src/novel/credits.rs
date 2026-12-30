use super::*;
/// Explicitly extract only the fields needed by the estimate.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Account{pub balance:u64,pub opus:bool,pub v5:bool}
impl Account{
    pub fn parse(value:&Value)->Option<Self>{
        let left=&value["trainingStepsLeft"];
        let balance=left["fixedTrainingStepsLeft"].as_u64()?.checked_add(left["purchasedTrainingSteps"].as_u64()?)?;
        if balance>9_007_199_254_740_991{return None;}
        let opus=value["active"]==true&&value["tier"].as_u64().is_some_and(|n|n>=3);
        Some(Self{balance,opus,v5:opus&&value["usage"]["isNegative"]==false})
    }
}
pub fn credits(token:&Token,ctx:&Context)->Result<Account>{
    let mut client=Connector::novel(token)?;
    let stream=client.exchange(Call::novel(NovelRoute::Balance,None)?,ctx)?;
    let v=serde_json::from_slice(&stream).map_err(|_|"无法识别额度响应")?;
    Account::parse(&v).ok_or_else(||"尚无法确定剩余额度".into())
}
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub struct Estimate{pub base:u32,pub extras:u32,pub encodings:u32}
impl Estimate{
    pub fn total(&self)->u32{self.base+self.extras+self.encodings}
    pub fn label(&self)->String{format!("预估 {} Anlas · 生成 {} · 参考 {} · 编码 {}",self.total(),self.base,self.extras,self.encodings)}
}
pub fn estimate_upscale([w,h]:[u32;2])->Option<u32>{
    Some(match w.checked_mul(h)?{0=>return None,1..=1_048_576=>1,1_048_577..=1_747_627=>2,
        1_747_628..=2_446_678=>3,2_446_679..=3_145_728=>4,_=>return None})
}
/// Local approximation for a list of individually submitted images. This is
/// never a quote or permission to charge. Err on the side of assuming a charge
/// for an unknown subscription, an image base or an exhausted V5 allowance.
pub fn estimate<'a>(jobs:impl IntoIterator<Item=(&'a Plan,&'a [Reference])>,account:Option<Account>,cache:&Encodings)->Option<Estimate>{
    let mut amount=Estimate::default();
    let mut needed=BTreeSet::new();
    let mut count=0;
    for (plan,refs) in jobs{
        count+=1;
        let p=&plan.params;
        if count>1024||preflight(p).is_err()||check_references(p,refs).is_err(){return None;}
        let n=p.width.checked_mul(p.height)?;
        if n>3_145_728{return None;}
        let old=is_v3(&p.model);let latest=is_v5(&p.model);
        let covered=account.is_some_and(|a|a.opus&&(!latest||a.v5))
            &&p.mode==Mode::Text&&p.steps<=28&&n<=FIT_LIMIT;
        let size=f64::from(n);
        let base=(size*2.951823174884865e-6+size*5.753298233447344e-7*f64::from(p.steps)).ceil();
        let boost=if old&&p.smea{if p.dynamic{1.4}else{1.2}}else{1.};
        let strength=if p.mode==Mode::Text{1.}else{p.strength};
        let cost=(base*boost*if latest{1.5}else{1.}*strength).ceil().max(2.)as u32;
        if cost>140{return None;}
        if !covered{amount.base+=cost;}
        if !old{
            if refs.first().is_some_and(|r|r.vibe){
                for r in refs{
                    let key=r.fingerprint(&p.model);
                    if cache.lookup(&key).is_none(){needed.insert(key);}
                }
                amount.extras+=2*(refs.len()as u32).saturating_sub(4);
            }else{amount.extras+=5*refs.len()as u32;}
        }
    }
    amount.encodings=2*needed.len()as u32;
    (count>0).then_some(amount)
}
