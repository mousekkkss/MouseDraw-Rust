//! Laboratory A16 binomial blur and fused high-pass enhancement, evaluated
//! with the same coefficients and edge convention as the other candidates.
#[inline(always)]
fn kernel(a:u32,b:u32,c:u32,d:u32,e:u32)->u32 {a+4*(b+d)+6*c+e}

fn horizontal(row:&[u16],out:&mut[u32]){
    let w=row.len();
    let edge=|x:usize|{
        let at=|p:usize|u32::from(row[p.min(w-1)]);
        kernel(at(x.saturating_sub(2)),at(x.saturating_sub(1)),at(x),at(x+1),at(x+2))
    };
    if w<5{
        for (i,d) in out.iter_mut().enumerate(){ *d=edge(i); }
        return;
    }
    for x in [0,1,w-2,w-1]{out[x]=edge(x);}
    for (dst,p) in out[2..w-2].iter_mut().zip(row.array_windows::<5>()){
        let [a,b,c,d,e]=p.map(u32::from);
        *dst=kernel(a,b,c,d,e);
    }
}

pub fn apply(src:&[u16],out:&mut[u16],tmp:&mut[u32],w:usize,h:usize,sharpen:bool){
    for i in 0..h+4{
        let row=i.saturating_sub(2).min(h-1)*w;
        horizontal(&src[row..][..w],&mut tmp[i%5*w..][..w]);
        if i<4{continue;}
        let p=|n:usize|&tmp[(i-n)%5*w..][..w];
        let [a,b,c,d,e]=[p(4),p(3),p(2),p(1),p(0)];
        let y=(i-4)*w;
        let dst=&mut out[y..][..w];
        let orig=&src[y..][..w];
        for x in 0..w{
            let blurred=((kernel(a[x],b[x],c[x],d[x],e[x])+128)>>8) as i32;
            dst[x]=if sharpen{(2*i32::from(orig[x])-blurred).clamp(0,65535)}else{blurred} as u16;
        }
    }
}

pub fn reference(src:&[u16],w:usize,h:usize,sharpen:bool)->Vec<u16>{
    let weights=[1,4,6,4,1];
    (0..w*h).map(|i|{
        let mut sum=0;
        for (y,dy) in weights.into_iter().enumerate(){
            for (x,dx) in weights.into_iter().enumerate(){
                let sy=(i/w+y).saturating_sub(2).min(h-1);
                let sx=(i%w+x).saturating_sub(2).min(w-1);
                sum+=dy*dx*i32::from(src[sy*w+sx]);
            }
        }
        let blur=(sum+128)/256;
        if sharpen{(2*i32::from(src[i])-blur).clamp(0,65535) as u16}else{blur as u16}
    }).collect()
}
