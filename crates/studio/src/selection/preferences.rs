use super::*;
use serde::{Deserialize,Serialize};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(super) struct Look{
    pub label:String,pub symbol:u8,pub group:bool,pub divider:bool,pub fill:Option<[u8;3]>,
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{
    options:Options,mode:u8,
    launch:Vec<u16>,enabled:bool,follow:bool,below:bool,compact:bool,
    looks:BTreeMap<u16,Look>,quick_color:[u8;3],quick_opacity:f32,quick_selected:bool,
    colored_channels:bool,
}

impl Default for Preferences{
    fn default()->Self{Self::read(&Selections::default())}
}
impl Preferences{
    fn read(state:&Selections)->Self{
        let s=&state.settings;
        let mut options=state.creative.as_ref().map_or(&state.options,|s|&s.options).clone();
        let mode=std::mem::take(&mut options.mode) as u8;
        Self{options,mode,
            launch:s.launch.clone(),enabled:s.enabled,follow:s.follow,below:s.below,compact:s.compact,looks:s.looks.clone(),
            quick_color:s.quick_color,quick_opacity:s.quick_opacity,quick_selected:s.quick_selected,
            colored_channels:state.channels.colored,
        }
    }
}
impl Selections{
    /// Compare exactly the persisted fields. Options only contains scalar values.
    /// A modal edit is deliberately invisible to autosave until it is confirmed.
    pub fn matches_preferences(&self,p:&Preferences)->bool{
        if let Some(old)=self.backup.as_deref(){return old==p;}
        let s=&self.settings;
        let options=Options{mode:Mode::Replace,..self.options};
        self.options.mode as u8==p.mode && options==p.options &&
        s.enabled==p.enabled && s.follow==p.follow && s.below==p.below &&
        s.compact==p.compact && s.quick_color==p.quick_color &&
        s.quick_opacity==p.quick_opacity && s.quick_selected==p.quick_selected &&
        self.channels.colored==p.colored_channels &&
        s.launch==p.launch && s.looks==p.looks
    }
    pub fn preferences(&self)->Preferences{
        self.backup.as_deref().cloned().unwrap_or_else(||Preferences::read(self))
    }
    pub fn restore_preferences(&mut self,mut prefs:Preferences){
        let s=&mut self.settings;
        let mut known=BTreeSet::new();
        prefs.launch.retain(|id|ui::ACTIONS.iter().any(|(code,_)|code==id)&&known.insert(*id));
        prefs.launch.truncate(128);
        prefs.looks.retain(|id,look|{
            look.label=look.label.trim().chars().filter(|c|!c.is_control()).take(32).collect();
            look.symbol=look.symbol.min(12);
            known.contains(id)
        });
        s.launch=prefs.launch;s.enabled=prefs.enabled;s.follow=prefs.follow;s.below=prefs.below;
        s.compact=prefs.compact;s.looks=prefs.looks;
        s.quick_color=prefs.quick_color;s.quick_selected=prefs.quick_selected;
        s.quick_opacity=prefs.quick_opacity.clamp(0.,1.);
        self.channels.colored=prefs.colored_channels;
        let mut o=prefs.options;
        o.mode=match prefs.mode{1=>Mode::Add,2=>Mode::Subtract,3=>Mode::Intersect,_=>Mode::Replace};
        o.feather=o.feather.clamp(0.,512.);o.radius=o.radius.clamp(0.,1200.);
        o.tolerance=o.tolerance.clamp(0.,255.);o.sample=o.sample.min(50);o.gap=o.gap.min(32);
        o.diameter=o.diameter.clamp(1.,1200.);o.hardness=o.hardness.clamp(0.,1.);o.opacity=o.opacity.clamp(0.,1.);
        o.spacing=o.spacing.clamp(0.01,1.);o.roundness=o.roundness.clamp(0.05,1.);
        o.angle=o.angle.clamp(-std::f32::consts::PI,std::f32::consts::PI);
        o.contrast=o.contrast.clamp(0.,100.);o.frequency=o.frequency.clamp(0.,100.);o.magnet=o.magnet.clamp(1.,256.);
        self.options=o;
        self.overlay.invalidate();
    }
    pub(super) fn backup_options(&mut self){
        if self.backup.is_none(){self.backup=Some(Box::new(Preferences::read(self)));}
    }
    pub(super) fn revert_options(&mut self){
        if let Some(old)=self.backup.take(){self.restore_preferences(*old);}
    }
    /// Temporary mask colors and tools must not become the next startup state.
    pub fn underlying_tool(&self)->Option<(Tool,[u8;3],[u8;3])>{
        self.quick.as_ref().map(|q|q.original).or(self.channels.previous).map(|p|(p.tool,p.fg,p.bg))
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn partial_and_invalid_customizations_are_normalized(){
        let mut state=Selections::default();
        let p:Preferences=serde_json::from_str(r#"{
            "launch":[30,30,0,65535,177], "mode":41, "quick_opacity":5,
            "looks":{"30":{"label":"  复\n制  ","symbol":88},"65535":{"label":"无效"}},
            "options":{"diameter":-1,"feather":-42,"angle":5}
        }"#).unwrap();
        state.restore_preferences(p);
        assert_eq!(state.settings.launch,[30,177]);
        assert_eq!(state.settings.looks.len(),1);
        assert_eq!(state.settings.looks[&30].label,"复制");
        assert_eq!(state.settings.looks[&30].symbol,12);
        assert_eq!(state.options.diameter,1.);
        assert_eq!(state.options.feather,0.);
        assert_eq!(state.options.angle,std::f32::consts::PI);
        assert_eq!(state.options.mode,Mode::Replace);
        assert_eq!(state.settings.quick_opacity,1.);
        assert!(state.matches_preferences(&state.preferences()));
    }

    #[test]
    fn cancel_preserves_committed_settings_during_modal_preview(){
        let mut state=Selections::default();
        state.options.mode=Mode::Subtract;
        state.channels.colored=true;
        state.settings.looks.insert(30,Look{
            label:"复制".into(),fill:Some([22,104,101]),divider:true,..Default::default()
        });
        let saved=state.preferences();
        let encoded=serde_json::to_string(&saved).unwrap();
        let decoded=serde_json::from_str::<Preferences>(&encoded).unwrap();
        assert!(state.matches_preferences(&decoded));
        state.backup_options();
        state.settings.looks.clear();
        state.settings.launch.reverse();
        state.options.mode=Mode::Intersect;
        state.channels.colored=false;
        state.backup_options();
        assert!(state.matches_preferences(&saved));
        assert_eq!(state.preferences(),saved);
        state.revert_options();
        assert!(state.matches_preferences(&saved));
        assert_eq!(state.options.mode,Mode::Subtract);
        state.settings.looks.clear();
        assert!(!state.matches_preferences(&saved));
        assert!(state.underlying_tool().is_none());
    }
}
