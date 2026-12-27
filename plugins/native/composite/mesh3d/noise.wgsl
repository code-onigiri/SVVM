// Normalized primitive bounds are [-1,1] on each axis.
fn random3(cell: vec3<f32>, seed: f32) -> vec3<f32> {
    var p = fract((cell + seed) * vec3<f32>(0.1031,0.1030,0.0973));
    p += dot(p, p.yxz + 33.33);
    return fract((p.xxy + p.yxx) * p.zyx);
}
fn simplex_corner(i:vec3<f32>, d:vec3<f32>, seed:f32) -> f32 {
    let r = max(0.6-dot(d,d),0.0);
    return r*r*r*r*dot(safe_normalize(random3(i,seed)-0.5),d);
}
fn octave(p:vec3<f32>, seed:f32) -> f32 {
    let kind = i32(u.noise[2].x);
    if kind == 3 { return random3(floor(p*4.0), seed).x; }
    if kind == 100 { return random3(floor(p),seed).x; }
    if kind == 104 {
        let i = floor(p+dot(p,vec3<f32>(1.0/3.0)));
        let d = p-i+dot(i,vec3<f32>(1.0/6.0));
        let order = step(d.yzx,d);
        let a = min(order,1.0-order.zxy);
        let b = max(order,1.0-order.zxy);
        return saturate(0.5 + 22.0*(simplex_corner(i,d,seed)+simplex_corner(i+a,d-a+1.0/6.0,seed)+simplex_corner(i+b,d-b+1.0/3.0,seed)+simplex_corner(i+1.0,d-0.5,seed)));
    }
    let cell=floor(p);
    let f=fract(p);
    if kind == 102 || kind == 103 {
        var first=10.0;
        var second=10.0;
        for(var j=0;j<27;j++){
            let off=vec3<f32>(f32(j%3),f32((j/3)%3),f32(j/9))-1.0;
            let dist=distance(f,off+random3(cell+off,seed));
            second=min(second,max(first,dist));
            first=min(first,dist);
        }
        return saturate(select(1.0-first*0.95,(second-first)*1.4,kind==103));
    }
    let t=f*f*f*(f*(f*6.0-15.0)+10.0);
    let dt=30.0*f*f*(f-1.0)*(f-1.0);
    var result=0.0;
    var curl=vec3<f32>(0.0);
    for(var j=0;j<8;j++){
        let corner=vec3<f32>(f32(j%2),f32((j/2)%2),f32(j/4));
        let g=random3(cell+corner,seed);
        let w=mix(1.0-t,t,corner);
        if kind==105 {
            let dw=dt*(2.0*corner-1.0)*w.yzx*w.zxy;
            curl+=cross(dw,g*2.0-1.0);
        }else{
            let n=select(g.x,0.5+dot(g-0.5,f-corner)*1.5,kind==101);
            result+=w.x*w.y*w.z*n;
        }
    }
    return saturate(select(result,length(curl)*0.38,kind==105));
}
fn noise_value(pos:vec3<f32>) -> f32 {
    let evo=u.noise[0].w;
    let detail=u.noise[2].y;
    var p=pos*u.noise[0].xyz+u.noise[1].xyz+vec3<f32>(0.37,0.53,0.71)*evo;
    var value=0.0;
    var total=0.0;
    var amplitude=1.0;
    for(var i=0;i<i32(ceil(detail));i++){
        let weight=amplitude*min(1.0,detail-f32(i));
        value+=weight*octave(p+vec3<f32>(evo*0.13*(f32(i)+1.0),0.0,0.0),u.noise[1].w+13.37*f32(i));
        total+=weight;
        amplitude*=0.5;
        p*=2.02;
    }
    let n=saturate((value/total-0.5)*(1.0+0.22*(detail-1.0))+0.5);
    return select(n,1.0-n,u.noise[3].w>0.5);
}
fn noise_color(v:Out) -> vec4<f32> {
    let mode=u.noise[6].x;
    let normal_matrix=mat3x3<f32>(u.n0.xyz,u.n1.xyz,u.n2.xyz);
    let dir=safe_normalize(transpose(normal_matrix)*(v.world-vec3<f32>(0.0,0.0,u.view.x)));
    let bound=select(vec3<f32>(-1.0),vec3<f32>(1.0),dir>=vec3<f32>(0.0));
    let far=abs(bound-v.local)/max(abs(dir),vec3<f32>(1e-6));
    let steps=u.noise[3].z;
    let dt=min(far.x,min(far.y,far.z))/steps;
    let threshold=u.noise[2].z;
    let soft=max(0.0025,u.noise[2].w*0.5);
    var accum=vec4<f32>(0.0);
    for(var i=0;i<i32(steps);i++){
        let p=v.local+dir*(f32(i)*dt);
        let n=noise_value(p);
        let factor=smoothstep(threshold-soft,threshold+soft,n);
        let color=mix(u.noise[4],u.noise[5],select(factor,p.y*0.5+0.5,mode==2.0));
        let sun=normalize(vec3<f32>(0.45,-0.75,0.48));
        if mode==1.0 {
            let alpha=(1.0-exp(-factor*u.noise[3].x*color.a*dt*2.8))*color.a;
            let light=0.6+0.4*saturate(dot(p,sun)*0.4+0.65)+u.noise[6].y*factor;
            accum+=vec4<f32>(color.rgb*light,1.0)*alpha*(1.0-accum.a);
            if accum.a>0.995 {break;}
        }else if mode==3.0 || n>=threshold {
            let d=vec3<f32>(0.01,0.0,0.0);
            let grad=vec3<f32>(noise_value(p+d.xyz),noise_value(p+d.yxz),noise_value(p+d.yzx))-n;
            let bump=normal_matrix*grad;
            var normal=v.normal;
            if mode==3.0 {normal-=bump*100.0*u.noise[3].y;}
            else if length(bump)>1e-6 {normal=-bump;}
            let lit=0.25+0.75*saturate(dot(safe_normalize(normal),sun))+u.noise[6].y;
            return vec4<f32>(color.rgb*lit,1.0)*color.a*u.tint.a;
        }
    }
    return accum*u.tint.a;
}
