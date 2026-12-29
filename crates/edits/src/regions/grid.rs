use super::*;
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Division{
    pub columns:i32,pub rows:i32,pub gap:i32,pub margin:i32,pub pixels:bool,
}
impl Default for Division{
    fn default()->Self{Self{columns:2,rows:2,gap:0,margin:0,pixels:false}}
}
impl Division{
    pub fn split(self,[x,y,w,h]:BoxPx,limit:usize)->Result<Vec<BoxPx>>{
        let error="区域太小或分区过密，请检查行列、间距及边距";
        let [mx,my,gap,m]=[self.columns,self.rows,self.gap,self.margin].map(i64::from);
        if mx<1||my<1||gap<0||m<0{return Err(error.into());}
        let [width,height]=[w,h].map(|n|i64::from(n)-2*m);
        if width<1||height<1{return Err(error.into());}
        let count=|n:i64,a:i64|if self.pixels{1+(n-1)/(a+gap)}else{a};
        let nx=count(width,mx);let ny=count(height,my);
        if nx*ny>limit.min(512) as i64{return Err(format!("最多还可生成 {limit} 个区域"));}
        let span=|i:i64,n:i64,extent:i64,step:i64|->Result<[i32;2]>{
            let usable=extent-gap*(n-1);
            if usable<n{return Err(error.into());}
            let boundary=|k:i64|if self.pixels{k*step}else{(usable*k+n/2)/n};
            let left=boundary(i)+gap*i;
            let right=(boundary(i+1)+gap*i).min(extent);
            if right<=left{return Err(error.into());}
            Ok([(m+left)as i32,(right-left)as i32])
        };
        let mut out=Vec::with_capacity((nx*ny)as usize);
        for r in 0..ny{
            let [dy,b]=span(r,ny,height,my)?;
            for c in 0..nx{
                let [dx,a]=span(c,nx,width,mx)?;
                out.push([x+dx,y+dy,a,b]);
            }
        }
        Ok(out)
    }
}
/// Sweep all unique boundaries. Extending matching spans vertically avoids
/// a useless grid of empty cells. The result never overlaps a manual slice.
pub fn gaps(items:&[Item],size:Coord,cap:usize)->Result<Vec<BoxPx>>{
    let [width,height]=size.map(|x|x as i32);
    let mut ys=BTreeSet::from([0,height]);
    for item in items{let [_,y,_,h]=limit(item.area,size);ys.extend([y,y+h]);}
    let mut output:Vec<BoxPx>=Vec::new();
    let mut prev=std::collections::BTreeMap::<(i32,i32),usize>::new();
    let mut spans=Vec::with_capacity(items.len()+1);
    let ys=ys.into_iter().collect::<Vec<_>>();
    for strip in ys.windows(2){
        let (top,height)=(strip[0],strip[1]-strip[0]);
        spans.clear();
        for entry in items{
            let [x,y,w,h]=limit(entry.area,size);
            if top>=y&&top<y+h{spans.push((x,x+w));}
        }
        spans.sort_unstable();
        spans.push((width,width));
        let mut start=0;
        let mut next=std::collections::BTreeMap::new();
        for &(a,b) in &spans{
            if a>start{
                let key=(start,a);
                let i=if let Some(&i)=prev.get(&key){
                    output[i][3]+=height;i
                }else{
                    if output.len()>=cap.min(4096){return Err("空隙数量过多，请简化切片或关闭自动补齐".into());}
                    output.push([start,top,a-start,height]);output.len()-1
                };
                next.insert(key,i);
            }
            start=start.max(b);
        }
        prev=next;
    }
    Ok(output)
}
/// Alignment indices are left, center-X, right, top, center-Y, bottom,
/// distribute horizontally, distribute vertically.
pub fn distribute(list:&mut [Item],chosen:&BTreeSet<usize>,size:Coord,method:usize)->Result<()>{
    let mut ids:Vec<_>=chosen.iter().copied().filter(|&i|i<list.len()).collect();
    if ids.is_empty(){return Err("请先选择区域".into());}
    if ids.iter().any(|&i|list[i].linked.is_some()){return Err("请先解除与图层的联动".into());}
    let frame=if ids.len()==1{[0,0,size[0] as i32,size[1] as i32]}
        else{union(ids.iter().map(|&i|list[i].area)).ok_or("所选区域无效")?};
    if method>=6{
        if ids.len()<3{return Err("均匀分布至少需要选中三个区域".into());}
        let a=(method-6).min(1);
        ids.sort_by_key(|&i|list[i].area[a]);
        let span=ids.iter().map(|&i|list[i].area[a+2]).sum::<i32>();
        let total=frame[a+2]-span;
        let n=(ids.len()-1) as f64;
        let mut offset=0;
        for (k,i) in ids.into_iter().enumerate(){
            let p=&mut list[i].area;
            let pos=frame[a]+offset+(total as f64*k as f64/n).round() as i32;
            p[a]=pos.clamp(0,size[a] as i32-p[a+2]);
            offset+=p[a+2];
        }
    }else{
        let a=method/3;
        for i in ids{
            let p=&mut list[i].area;
            p[a]=frame[a]+(frame[a+2]-p[a+2])*(method%3)as i32/2;
        }
    }
    Ok(())
}
