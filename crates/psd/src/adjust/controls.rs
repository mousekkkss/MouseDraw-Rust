use super::*;
const HUES:[&str;6]=["Rd  ","Yllw","Grn ","Cyn ","Bl  ","Mgnt"];
const RGB:[&str;3]=["Rd  ","Grn ","Bl  "];
fn flag(fields:&Fields,key:&str)->Option<bool>{
    match fields.get(key){Some(Field::Bool(n))=>Some(*n),None=>Some(false),_=>None}
}
fn mono(a:&mut Adjustment,fields:&Fields)->Option<()>{
    for (v,key) in a.values.iter_mut().zip(HUES){*v=descriptor::number(fields,key,*v)?;}
    a.tint=flag(fields,"useTint")?;
    if let Some(Field::Object(_,f))=fields.get("tintColor"){
        for (n,key) in a.fg.iter_mut().zip(RGB){
            let value=descriptor::number(f,key,-1.)?;
            if !(0.0..=255.).contains(&value){return None;}
            *n=tone::word(value*257.);
        }
    }else if a.tint{return None;}
    Some(())
}
fn read_mixer(a:&mut Adjustment,p:&mut Slice<'_>)->Option<()>{
    p.version(1)?;a.monochrome=p.n()?!=0;
    let mut group=|v:&mut [f64]|{
        p.fill(&mut v[..3])?;
        p.n()?;
        v[3]=p.signed()?;
        Some(())
    };
    if !a.monochrome{for v in a.values.chunks_exact_mut(4){group(v)?;}}
    group(&mut a.gray)
}
fn read_bc(a:&mut Adjustment,native:&Block,modern:Option<&Block>)->Option<()>{
    if let Some((_,data))=modern{
        let f=Slice(data).fields()?;
        if !f.contains_key("Brgh")&&!f.contains_key("Cntr"){return None;}
        if flag(&f,"Lab ")?{return None;}
        a.values[0]=descriptor::number(&f,"Brgh",0.)?;
        a.values[1]=descriptor::number(&f,"Cntr",0.)?;
    }else{
        let mut p=Slice(&native.1);
        p.fill(&mut a.values)?;
        p.n()?;
        if p.flag()?{return None;}
    }
    Some(())
}
pub(super) fn read(native:&Block,modern:Option<&Block>,free:usize)->Option<Adjustment>{
    let (k,data)=native;
    let cmd=if k==b"CgEd"{84}else{command(k)?};
    if data.len()>4<<20||data.len().saturating_mul(5)>free
        ||modern.is_some_and(|(_,d)|d.len()>128<<10||d.len().saturating_mul(12)>free){return None;}
    let mut a=Adjustment::new(cmd,[0;3],[255;3]).ok()?;
    let mut p=Slice(data);
    match cmd{
        78=>curves::read_levels(&mut p,&mut a)?,
        79=>curves::read(&mut p,&mut a)?,
        80=>{
            if !matches!(p.n()?,1|2){return None;}
            a.colorize=p.flag()?;p.take(1)?;
            p.fill(&mut a.toning)?;a.toning[0]=a.toning[0].rem_euclid(360.);
            p.fill(&mut a.values)?;
            for b in &mut a.bands{p.fill(&mut b.angles)?;p.fill(&mut b.shift)?;}
        }
        81=>{p.fill(&mut a.values)?;a.preserve=p.flag()?;}
        82=>mono(&mut a,&p.fields()?)?,
        83=>{}
        84=>read_bc(&mut a,native,modern)?,
        85=>{
            p.version(1)?;
            for v in &mut a.values{*v=f32::from_be_bytes(p.take(4)?.try_into().ok()?) as f64;}
        }
        86=>{
            let f=p.fields()?;
            a.values[0]=descriptor::number(&f,"vibrance",0.)?;
            a.values[1]=descriptor::number(&f,"Strt",0.)?;
        }
        87=>{
            a.fg=match p.n()?{
                2=>ramps::rgb(&mut p)?,
                3=>{
                    let v=[p.big()?,p.big()?,p.big()?];
                    if v.iter().any(|n|*n>65536){return None;}
                    ramps::xyz(v.map(|n|n as f64/32768.))
                }
                _=>return None,
            };
            a.values[0]=p.big()? as f64/100.;
            a.values[1]=if p.flag()?{1.}else{0.};
        }
        88=>read_mixer(&mut a,&mut p)?,
        89=>a=ramps::lookup(&mut p,a,free)?,
        90|91=>a.values[0]=p.n()? as f64,
        92=>ramps::read(&mut p,&mut a)?,
        93=>{p.version(1)?;a.relative=p.n()?==0;p.take(8)?;p.fill(&mut a.values)?;}
        _=>return None,
    }
    a.validate().ok()?;
    Some(a)
}
fn int(v:f64)->Field{Field::Int(v.round()as i32)}
pub(super) fn brightness(a:&Adjustment)->Block{
    let mut p=Pack::default();
    p.fields(&Fields::from([
        ("Vrsn".into(),Field::Int(1)),("Brgh".into(),int(a.values[0])),("Cntr".into(),int(a.values[1])),
        ("means".into(),Field::Int(127)),("Lab ".into(),Field::Bool(false)),
        ("useLegacy".into(),Field::Bool(false)),("Auto".into(),Field::Bool(false))
    ]));
    p.0.resize(p.0.len().next_multiple_of(4),0);
    (*b"CgEd",p.0)
}
fn black_and_white(a:&Adjustment)->Fields{
    let mut f=HUES.into_iter().zip(&a.values).map(|(k,&v)|(k.into(),int(v))).collect::<Fields>();
    let rgb=RGB.into_iter().zip(a.fg).map(|(k,v)|(k.into(),Field::Real(v as f64/257.))).collect();
    f.insert("useTint".into(),Field::Bool(a.tint));
    f.insert("tintColor".into(),Field::Object("RGBC".into(),rgb));
    f.insert("bwPresetKind".into(),Field::Int(0));
    f.insert("blackAndWhitePresetFileName".into(),Field::Text(String::new()));
    f
}
fn mixer(a:&Adjustment,p:&mut Pack){
    p.n(1);p.n(u16::from(a.monochrome));
    let mut group=|v:&[f64]|{p.append(&v[..3]);p.n(0);p.signed(v[3]);};
    if !a.monochrome{for v in a.values.chunks_exact(4){group(v);}}
    group(&a.gray);
    p.0.resize(44,0);
}
pub(super) fn write(program:&Program,ctx:&Context)->Res<Vec<u8>>{
    let a=&program.settings;
    let v=&a.values;
    let mut p=Pack::default();
    match a.command{
        78=>curves::levels(&mut p,a),
        79=>curves::write(&mut p,a),
        80=>{
            p.n(2);p.byte(a.colorize);p.byte(false);
            let mut toning=a.toning;
            toning[0]=(toning[0]+180.).rem_euclid(360.)-180.;
            p.append(&toning);p.append(v);
            for band in &a.bands{p.append(&band.angles);p.append(&band.shift);}
        }
        81=>{p.append(v);p.byte(a.preserve);}
        82=>p.fields(&black_and_white(a)),
        83=>{}
        84=>{p.append(v);p.n(127);p.n(0);}
        85=>{p.n(1);for &n in v{p.0.extend_from_slice(&(n as f32).to_be_bytes());}}
        86=>p.fields(&Fields::from([("vibrance".into(),int(v[0])),("Strt".into(),int(v[1]))])),
        87=>{
            p.n(2);ramps::color(&mut p,a.fg);p.big((v[0]*100.).round()as u32);p.byte(v[1]>0.);
        }
        88=>mixer(a,&mut p),
        89|94|95=>ramps::cube(&mut p,program,ctx)?,
        90|91=>p.signed(v[0]),
        92=>ramps::write(&mut p,a),
        93=>{p.n(1);p.n(u16::from(!a.relative));p.0.extend_from_slice(&[0;8]);p.append(v);}
        _=>return Err(BAD.into()),
    }
    Ok(p.0)
}
