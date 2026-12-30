//! Conditional read of a stored perspective selection. A rejected recipe
//! leaves the plane unclaimed, making the whole legacy archive unreadable.
use serde_json::Value;

type Point=[f64;2];
type Quad=[Point;4];

fn number(v:&Value)->Option<f64> {
    v.as_f64().filter(|n|n.abs()<=10_000_000.)
}
fn point(v:&Value)->Option<Point> {
    Some([number(&v["x"])?,number(&v["y"])?])
}
fn index(v:&Value,limit:usize)->Option<usize> {
    let i=usize::try_from(v.as_u64()?).ok()?;
    (i<limit).then_some(i)
}
fn orient(a:Point,b:Point,c:Point)->f64 {
    (b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0])
}

fn valid_quad(q:&Quad)->bool {
    let extent=(0..2).map(|axis| {
        let vs=q.iter().map(|p|p[axis]);
        vs.clone().fold(f64::NEG_INFINITY,f64::max)-vs.fold(f64::INFINITY,f64::min)
    }).fold(0.,f64::max);
    let area=(orient(q[0],q[1],q[2])+orient(q[0],q[2],q[3]))*0.5;
    if extent<0.025 || area<0.001f64.max(extent*extent*1e-7) { return false; }
    // The homogeneous corner weights are the signed areas of the
    // opposite triangles, normalized by the first. This also rules out
    // crossing edges, collapsed vertices and a pole within the patch.
    let first=orient(q[1],q[2],q[3]);
    first>=1e-9 && (0..4).all(|i| {
        let a=q[i];
        let b=q[(i+1)%4];
        let turn=orient(a,b,q[(i+2)%4]);
        (a[0]-b[0]).hypot(a[1]-b[1])>=0.01 && turn>=extent*extent*1e-8
            && (1e-5..=1e5).contains(&(turn/first))
    })
}
fn outside(a:&Quad,b:&Quad)->bool {
    (0..4).any(|i| {
        let p=a[i];
        let q=a[(i+1)%4];
        let epsilon=(q[0]-p[0]).hypot(q[1]-p[1]).max(1.)*1e-6;
        b.iter().all(|&v|orient(p,q,v)<=epsilon)
    })
}

fn valid_mesh(v:&Value)->Option<()> {
    let data=v["pins"].as_array()?;
    let panels=v["faces"].as_array()?;
    let locks=v["locks"].as_array()?;
    if !(4..=96).contains(&data.len()) || !(1..=24).contains(&panels.len()) || locks.len()>96 {
        return None;
    }
    let mut pins=Vec::with_capacity(data.len());
    for p in data {pins.push([point(&p["from"])?,point(&p["to"])?]);}
    let mut used=vec![false;data.len()];
    let mut edges=Vec::with_capacity(4*panels.len());
    let mut patches:Vec<[Quad;2]>=Vec::with_capacity(panels.len());
    for face in panels {
        if face.as_array()?.len()!=4 {return None;}
        let mut corners=[0;4];
        for (i,target) in corners.iter_mut().enumerate(){
            *target=index(&face[i],pins.len())?;
            used[*target]=true;
        }
        for i in 0..4 {
            edges.push((corners[i],corners[(i+1)%4]));
        }
        let patch=[0,1].map(|view|corners.map(|i|pins[i][view]));
        for (view,q) in patch.iter().enumerate() {
            if !valid_quad(q) || patches.iter().any(|p|!outside(&p[view],q)&&!outside(q,&p[view])) {
                return None;
            }
        }
        patches.push(patch);
    }
    if used.contains(&false) {return None;}
    for lock in locks {
        let axis=match lock["axis"].as_str()? { "v"=>0,"h"=>1,_=>return None };
        let a=index(&lock["a"],pins.len())?;
        let b=index(&lock["b"],pins.len())?;
        if !(edges.contains(&(a,b)) || edges.contains(&(b,a)))
            || (pins[a][1][axis]-pins[b][1][axis]).abs()>1e-5
        {
            return None;
        }
    }
    Some(())
}

pub(super) fn selected(v:&Value,size:[u32;2])->Option<()> {
    let options=&v["options"];
    if v["version"]!=1 || v["selected"]!=true
        || !(1..=160).contains(&v["sourceId"].as_str()?.encode_utf16().count())
        || !matches!(v["filter"].as_str()?,"nearest"|"linear"|"cubic")
        || !matches!(options["outer"].as_str()?,"full"|"fade"|"planes")
    {return None;}
    number(&options["radius"])?;
    for field in ["sourceHash","resultHash"] {
        let digest=v[field].as_str()?;
        if digest.len()!=64 || !digest.bytes().all(|c|c.is_ascii_digit()||matches!(c,b'a'..=b'f')) {
            return None;
        }
    }
    let r=&v["region"];
    let start=point(r)?;
    for (axis,name) in ["w","h"].into_iter().enumerate() {
        let width=number(&r[name])?;
        let end=(start[axis]+width-1e-8).ceil().min(size[axis] as f64);
        if width<=0. || end<=(start[axis]+1e-8).floor().max(0.) {return None;}
    }
    valid_mesh(&v["layout"])
}
