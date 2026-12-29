use super::*;
/// Row-major 2D projective mapping in document coordinates. Pixel (x,y)
/// occupies [x,x+1) × [y,y+1), with its sample at (x+0.5,y+0.5).
#[derive(Debug,Clone,Copy,PartialEq,Serialize,Deserialize)]
pub struct Matrix(pub [f64;9]);
impl Default for Matrix{fn default()->Self{Self::IDENTITY}}
impl Matrix{
    pub const IDENTITY:Self=Self([1.,0.,0.,0.,1.,0.,0.,0.,1.]);
    pub fn translation([x,y]:Pt)->Self{Self([1.,0.,x,0.,1.,y,0.,0.,1.])}
    pub fn scale([x,y]:Pt)->Self{Self([x,0.,0.,0.,y,0.,0.,0.,1.])}
    pub fn rotation(a:f64)->Self{let (s,c)=a.sin_cos();Self([c,-s,0.,s,c,0.,0.,0.,1.])}
    pub fn about(self,p:Pt)->Self{
        Self::translation([-p[0],-p[1]]).then(self).then(Self::translation(p))
    }
    pub fn then(self,next:Self)->Self{
        let mut m=[0.;9];
        for i in 0..3{for j in 0..3{
            m[i*3+j]=(0..3).map(|k|next.0[i*3+k]*self.0[k*3+j]).sum();
        }}
        Self(m)
    }
    pub fn inverse(self)->Result<Self>{
        let [a,b,c,d,e,f,g,h,i]=self.0;
        let cof=[e*i-f*h,c*h-b*i,b*f-c*e,f*g-d*i,a*i-c*g,c*d-a*f,d*h-e*g,b*g-a*h,a*e-b*d];
        let det=a*cof[0]+b*cof[3]+c*cof[6];
        if !det.is_finite()||det.abs()<1e-16{return Err(INVALID.into());}
        let result=cof.map(|v|v/det);
        if result.iter().any(|v|!v.is_finite()){return Err(INVALID.into());}
        Ok(Self(result))
    }
    #[inline]
    pub fn map(self,[x,y]:Pt)->Pt{
        let [a,b,c,d,e,f,g,h,i]=self.0;
        let v=(g*x+h*y+i).recip();
        [(a*x+b*y+c)*v,(d*x+e*y+f)*v]
    }
    fn square(quad:Quad)->Result<Self>{
        if !convex(quad){return Err(INVALID.into());}
        let [p,q,r,s]=quad;
        let a=sub(q,r);let b=sub(s,r);
        let m=sub(sub(p,q),sub(s,r));
        let determinant=cross(a,b);
        let u=cross(m,b)/determinant;let v=cross(a,m)/determinant;
        let mat=Self([q[0]*(1.+u)-p[0],s[0]*(1.+v)-p[0],p[0],
            q[1]*(1.+u)-p[1],s[1]*(1.+v)-p[1],p[1],u,v,1.]);
        if mat.0.iter().all(|n|n.is_finite())&&u.min(v).min(u+v)>-1.+1e-10{Ok(mat)}else{Err(INVALID.into())}
    }
    pub fn projection(from:Quad,to:Quad)->Result<Self>{
        Ok(Self::square(from)?.inverse()?.then(Self::square(to)?))
    }
}
pub fn convex(p:Quad)->bool{
    let mut sign=0.;
    for i in 0..4{
        if !valid(p[i]){return false;}
        let a=sub(p[(i+1)%4],p[i]);let b=sub(p[(i+2)%4],p[(i+1)%4]);
        let area=cross(a,b);
        if area.abs()<1e-8||area*sign<0.{return false;}
        sign=area;
    }
    true
}
#[inline]pub fn cross(a:Pt,b:Pt)->f64{a[0]*b[1]-a[1]*b[0]}
#[inline]pub fn sub(a:Pt,b:Pt)->Pt{[a[0]-b[0],a[1]-b[1]]}
#[inline]pub fn add(a:Pt,b:Pt)->Pt{[a[0]+b[0],a[1]+b[1]]}
#[inline]pub fn scale(a:Pt,t:f64)->Pt{[a[0]*t,a[1]*t]}
pub fn mix(a:Pt,b:Pt,t:f64)->Pt{add(a,scale(sub(b,a),t))}
pub fn bilinear([a,b,c,d]:Quad,[x,y]:Pt)->Pt{mix(mix(a,b,x),mix(d,c,x),y)}
