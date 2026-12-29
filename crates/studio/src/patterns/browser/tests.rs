use super::*;

#[test]
fn import_is_staged_and_cancel_restores_the_catalog_selection(){
    let store=Store::default();let mut ui=Browser::new(&store,None);
    let stock=builtins();
    let original=ui.entries(&store);ui.click(&original,5,false,true);
    assert_eq!(ui.chosen,BTreeSet::from([1,2,3,4,5]));
    ui.import(files::Pack{entries:stock[..3].to_vec(),folder:"纸纹".into(),warnings:vec![]});
    assert_eq!(ui.chosen.len(),3);
    let incoming=ui.entries(&store);ui.click(&incoming,u64::MAX-1,false,false);
    let action=ui.confirm(&incoming,&store,Use::Select).unwrap();
    let Act::Task(Task::Save(proposal,After::Import(first),false))=action else{panic!("expected a staged import")};
    assert_eq!(proposal.get(first).unwrap().name,stock[0].name);
    assert_eq!(proposal.get(first+1).unwrap().name,stock[2].name);
    assert_eq!(proposal.index.rows[0].folder,"纸纹");
    assert!(store.tiles.is_empty());
    assert!(ui.back());
    assert!(!ui.pending());assert_eq!(ui.chosen,BTreeSet::from([1,2,3,4,5]));
    assert_eq!(ui.current,5);
}

#[test]
fn search_never_leaves_hidden_patterns_selected_for_changes(){
    let mut store=Store::default();let stock=builtins();
    let first=store.add(stock[..3].to_vec(),"条纹").unwrap();
    let mut ui=Browser::new(&store,None);ui.focus(first,Some("条纹".into()));
    let visible=ui.entries(&store);ui.click(&visible,first+2,false,true);
    assert_eq!(ui.chosen.len(),3);
    ui.query=stock[1].name.clone();
    let visible=ui.entries(&store);ui.reconcile(&visible);
    assert_eq!(ui.chosen,BTreeSet::from([first+1]));
    for mode in [Use::Select,Use::Layer,Use::Stamp]{
        let action=ui.confirm(&visible,&store,mode).unwrap();
        let Act::Choose(id,ref p,selected)=action else{panic!("expected a pattern")};
        assert_eq!(id,first+1);assert_eq!(p.name,stock[1].name);assert!(selected==mode);
    }
}
