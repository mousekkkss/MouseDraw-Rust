//! No credentials, peer capabilities or server addresses in the MDS state.
use super::*;
use mousedraw_vault::{Slot,Token,Vault};
use zeroize::{Zeroize,Zeroizing};

#[derive(Clone)]
pub(super) enum Auth{
    Temporary(Arc<Token>),
    Device(Vault),
}
impl Auth{
    pub fn load(&self)->Result<Arc<Token>>{
        match self{
            Self::Temporary(k)=>Ok(k.clone()),
            Self::Device(v)=>v.load(Slot::NovelAi)?.map(Arc::new).ok_or_else(||"请先设置本机密钥".into()),
        }
    }
}
enum Status{
    Saved(bool),Balance(generation::novel::Account),Removed,Connected(rat::Client,Arc<rat::Catalog>),
}
#[derive(Default)]
pub(super) struct Services{
    checked:bool,
    pub present:bool,
    pub account:Option<generation::novel::Account>,
    pub key:Zeroizing<String>,
    temporary:Option<Arc<Token>>,
    pub dialog:bool,
    pub forget:bool,
    pub info:String,
    pub port:String,
    pub rat:Option<rat::Client>,
    pub catalog:Option<Arc<rat::Catalog>>,
    pub encodings:generation::novel::Encodings,
    pub version:u64,
    task:Option<Ticket<Status>>,
}
impl Services{
    pub fn auth(&self,d:&Desk)->Result<Auth>{
        if let Some(key)=&self.temporary{return Ok(Auth::Temporary(key.clone()));}
        if !self.present{return Err("请先在「密钥」中输入或保存访问令牌".into());}
        Ok(Auth::Device(d.vault.clone()))
    }
    pub fn transient(&self)->bool{self.temporary.is_some()}
    pub fn busy(&self)->bool{self.task.is_some()}
    pub fn dismiss(&mut self){self.key.zeroize();self.dialog=false;self.forget=false;}
    fn changed(&mut self){
        self.version=self.version.wrapping_add(1);
        self.encodings.clear();
        self.account=None;
    }
    pub fn init(&mut self,d:&Desk){
        if self.checked{return;}
        self.checked=true;
        self.port=rat::DEFAULT_PORT.to_string();
        if d.vault.available(){
            let v=d.vault.clone();
            if let Err(e)=self.schedule(d,move|_|Ok(Status::Saved(v.has(Slot::NovelAi)?))){
                self.info=e;
            }
        }
    }
    fn schedule<F>(&mut self,d:&Desk,f:F)->Result<()>
        where F:FnOnce(&Work)->Result<Status>+Send+'static{
        if self.busy(){return Err("正在查询账户或模型，请稍候".into());}
        self.task=Some(d.resources.queue()?.submit(Priority::Background,12*MIB,f)?);
        self.info.clear();
        Ok(())
    }
    pub fn accept(&mut self,d:&Desk,persist:bool)->Result<()>{
        if self.busy(){return Err("请等待上一次请求完成".into());}
        let token=Arc::new(Token::new(std::mem::take(&mut self.key))?);
        if persist{
            let v=d.vault.clone();
            self.schedule(d,move|_|{
                v.save(Slot::NovelAi,&token)?;
                Ok(Status::Saved(true))
            })?;
        }else{
            self.changed();
            self.temporary=Some(token);
            self.info="本次使用，退出后清除".into();
        }
        Ok(())
    }
    pub fn forget(&mut self,d:&Desk)->Result<()>{
        let v=d.vault.clone();
        self.key.zeroize();self.forget=false;
        if self.temporary.take().is_some(){
            self.changed();self.info="已清除本次会话的密钥".into();
            return Ok(());
        }
        self.schedule(d,move|_|{v.remove(Slot::NovelAi)?;Ok(Status::Removed)})
    }
    pub fn balance(&mut self,d:&Desk)->Result<()>{
        let auth=self.auth(d)?;
        self.schedule(d,move|ctx|{
            let token=auth.load()?;
            Ok(Status::Balance(generation::novel::credits(&token,ctx)?))
        })
    }
    pub fn disconnect(&mut self,d:&mut Desk){
        self.rat=None;
        self.catalog=None;
        d.lan.set_rat_service(None);
        self.version=self.version.wrapping_add(1);
    }
    pub fn connect(&mut self,d:&mut Desk,paired:bool,refresh:bool)->Result<()>{
        if self.busy(){return Err("请等待上一次查询完成".into());}
        let live=if paired{
            Some(d.lan.rat_client().ok_or("请先请电脑在局域网面板为这台设备启用 Rat Image")?)
        }else{None};
        let port=if !paired{self.port.trim().parse::<u16>().map_err(|_|"请输入有效的本机端口")?}else{0};
        let existing=self.rat.as_ref().filter(|r|if let Some(client)=&live{r.same_instance(client)}else{r.local_port()==Some(port)}).cloned();
        if existing.is_none(){self.disconnect(d);}
        self.schedule(d,move|ctx|{
            let client=if let Some(c)=existing.or(live){c}else{rat::Client::new(port)?};
            let catalog=client.catalog(refresh,&||ctx.cancelled())?;
            Ok(Status::Connected(client,catalog))
        })
    }
    pub fn tick(&mut self,d:&mut Desk){
        if self.rat.as_ref().is_some_and(|v|v.is_remote()&&d.lan.rat_client().is_none_or(|c|!c.same_instance(v))){
            self.disconnect(d);self.info="电脑已停止共享本次服务".into();
        }
        let Some(r)=self.task.as_mut().and_then(Ticket::try_take)else{return;};
        self.task=None;
        match r{
            Ok(Status::Saved(value))=>{
                self.changed();self.temporary=None;
                self.present=value;
                self.info=if value{"本机已保存密钥"}else{"未设置密钥"}.into();
            }
            Ok(Status::Removed)=>{
                self.changed();self.present=false;self.info="已移除本机密钥".into();
            }
            Ok(Status::Balance(a))=>{
                self.account=Some(a);
                self.info=format!("剩余 {} Anlas",a.balance);
            }
            Ok(Status::Connected(client,catalog))=>{
                if client.is_remote()&&d.lan.rat_client().is_none_or(|c|!client.same_instance(&c)){
                    self.info="连接已改变，请重新授权".into();return;
                }
                if !d.android&&!client.is_remote(){d.lan.set_rat_service(Some(client.clone()));}
                self.version=self.version.wrapping_add(1);
                self.info=format!("{} 个工作流 · {} 项本机资源",catalog.flows.len(),catalog.items.len());
                self.catalog=Some(catalog);
                self.rat=Some(client);
            }
            Err(e)=>self.info=e,
        }
    }
}
