use crate::document::MosaicShape;
use std::fmt::Write;

// geq runs independently per plane. Compute a single sample point in registers
// 0,1 for that plane, after the size animation has finished using its scratch registers.
pub(super) fn append(out: &mut String, shape: MosaicShape, size: &str) {
    use MosaicShape::*;
    let mut point = String::new();
    match shape {
        Rectangle | Circle => {
            for (i, axis, limit) in [(0, 'X', 'W'), (1, 'Y', 'H')] {
                write!(point, "st(2,floor({axis}/ld(9))*ld(9));st({i},(ld(2)+min({limit},ld(2)+ld(9)))/2);").unwrap();
            }
        }
        Triangle | Delaunay => {
            // Between staggered rows, each triangle has one horizontal edge.
            // The apex row is offset by half a tile from the base row. Small
            // horizontal perturbations preserve this lattice's Delaunay edges.
            point.push_str("st(2,(X+0.5)/ld(9));st(3,(Y+0.5)/(ld(9)*sqrt(0.75)));\
                st(4,floor(ld(3)));st(3,ld(3)-ld(4));st(5,mod(ld(4),2)/2);\
                st(6,floor(ld(2)-ld(5)+0.5)+ld(5));");
            // 6 = top vertex; 7,8 = bottom vertices to the left and right.
            let vertex = |x: &str, row: &str| if shape == Triangle { x.to_owned() } else {
                format!("({x}+0.12*sin(({x})*37.1+({row})*71.3))")
            };
            let top = vertex("ld(6)", "ld(4)");
            let left = vertex("ld(6)-0.5", "ld(4)+1");
            let right = vertex("ld(6)+0.5", "ld(4)+1");
            let prev = vertex("ld(6)-1", "ld(4)");
            let next = vertex("ld(6)+1", "ld(4)");
            if shape == Delaunay {
                // Stay in the same strip as the displaced lower edge, even
                // where it crosses the nominal half-step between columns.
                write!(point, "st(6,ld(6)-lt(ld(2),{left})+gt(ld(2),{right}));").unwrap();
            }
            write!(point, "st(7,{left});st(8,{right});st(0,{top});\
                st(1,lt(ld(2),lerp(ld(0),ld(7),ld(3))));st(5,gt(ld(2),lerp(ld(0),ld(8),ld(3))));\
                st(0,(ld(0)+if(ld(1),{prev}+ld(7),if(ld(5),{next}+ld(8),ld(7)+ld(8))))*ld(9)/3);\
                st(1,(ld(4)+(2-ld(1)-ld(5))/3)*ld(9)*sqrt(0.75));").unwrap();
        }
        Hexagon => {
            // Nearest of the two interleaved rectangular lattices.
            point.push_str("st(2,(X+0.5)/ld(9));st(3,(Y+0.5)/ld(9));\
                st(4,round(ld(2)));st(5,round(ld(3)/sqrt(3))*sqrt(3));\
                st(6,floor(ld(2))+0.5);st(7,(floor(ld(3)/sqrt(3))+0.5)*sqrt(3));\
                st(8,lt((ld(2)-ld(4))^2+(ld(3)-ld(5))^2,(ld(2)-ld(6))^2+(ld(3)-ld(7))^2));\
                st(0,ld(9)*if(ld(8),ld(4),ld(6)));st(1,ld(9)*if(ld(8),ld(5),ld(7)));");
        }
        Voronoi => {
            // Stable sites keep paused, scrubbed and exported frames identical.
            point.push_str("st(2,(X+0.5)/ld(9));st(3,(Y+0.5)/ld(9));st(4,2);");
            for y in -1..=1 {
                for x in -1..=1 {
                    write!(point, "st(5,floor(ld(2))+{x}+0.5);st(6,floor(ld(3))+{y}+0.5);\
                        st(7,ld(5)+0.28*sin(12.9898*ld(5)+78.233*ld(6)));\
                        st(6,ld(6)+0.28*sin(44.1*ld(5)+31.7*ld(6)));\
                        st(8,(ld(2)-ld(7))^2+(ld(3)-ld(6))^2);\
                        if(lt(ld(8),ld(4)),st(4,ld(8));st(0,ld(7)*ld(9));st(1,ld(6)*ld(9)));").unwrap();
                }
            }
        }
    }
    out.push_str("format=gbrap,geq=interpolation=nearest");
    for (plane, sample) in [("r", "r"), ("g", "g"), ("b", "b"), ("a", "alpha")] {
        let mask = if shape == Circle && plane == "a" {
            "*lte((X+0.5-ld(0))^2+(Y+0.5-ld(1))^2,ld(9)^2/4)"
        } else { "" };
        write!(out, ":{plane}='st(9,{size});if(lte(ld(9),1),{sample}(X,Y),\
            {point}{sample}(clip(floor(ld(0)),0,W-1),clip(floor(ld(1)),0,H-1)){mask})'").unwrap();
    }
    out.push(',');
}
