use super::*;

// Swept state-variable bandpass. One expression per channel keeps the integrators independent.
fn wah(out: &mut String, a: &Audio<'_>, sweep: &str, first: usize) {
    let low = a.n(first);
    let span = a.n(first + 1) - low;
    let damping = 1. / a.n(first + 2).max(0.01);
    let band = format!(
        "st(1,tan(PI*clip({low}+({span})*({sweep}),1,0.49*s)/s));\
        st(2,(ld(3)+ld(1)*(val(ch)-ld(4)))/(1+ld(1)*(ld(1)+{damping})));\
        st(3,2*ld(2)-ld(3));st(4,ld(4)+2*ld(1)*ld(2));{damping}*ld(2)"
    );
    if a.stereo {
        write!(out, ",aeval=exprs='{band}|{band}':c=stereo").unwrap();
    } else {
        write!(out, ",aeval=exprs='{band}':c=mono").unwrap();
    }
}
pub(super) fn render(out: &mut String, a: &Audio<'_>) {
    if !a.animated(0) && a.n(0) == 0. { return; }
    let mix = a.animated(0) || a.n(0) < 100.;
    let id = a.seed;
    if mix {
        write!(out, ",asplit[dry{id}][wet{id}];[wet{id}]anull").unwrap();
    }
    match a.id() {
        "FlangerEffect" => {
            let width = a.n(2).clamp(0., 30.);
            let _ = write!(
                out,
                ",flanger=delay={width}:depth={}:regen={}:width={}:speed={}:shape=sinusoidal:phase={}:interp=linear",
                width * a.n(3).clamp(0., 100.) / 100.,
                if a.on(5) { -a.n(4) } else { a.n(4) }.clamp(-95., 95.),
                100.,
                a.n(1).clamp(0.1, 10.),
                if a.stereo { 25. } else { 0. }
            );
        }
        "AutoWahEffect" => {
            let coefficient = |seconds: f32| 1. - (-1. / (seconds * a.rate as f32)).exp();
            let sweep = format!(
                "st(0,ld(0)+(abs(val(ch))-ld(0))*if(gt(abs(val(ch)),ld(0)),{},{}));min(1,ld(0))",
                coefficient(a.n(4)),
                coefficient(a.n(5))
            );
            wah(out, a, &sweep, 1);
        }
        "PhaserEffect" => {
            let _ = write!(
                out,
                ",aphaser=in_gain=1:out_gain={}:delay={}:decay={}:speed={}:type=sinusoidal",
                1.,
                ((a.n(2) + a.n(3)) * 0.00005).clamp(0.1, 5.),
                (a.n(4) * 0.8).clamp(0., 0.99),
                a.n(1).clamp(0.1, 2.)
            );
        }
        "WahWahEffect" => {
            wah(out, a, &format!("0.5-0.5*cos(2*PI*(t+{})*{})", a.elapsed, a.n(1)), 2);
        }
        "RobotEffect" => {
            let fft = (2f32.powf(a.n(1).clamp(8., 12.)) as usize).clamp(256, 4096);
            let hop = (135. - a.n(2).clamp(0., 100.) * 1.).clamp(35., 135.);
            let overlap = 1. - hop / 256.;
            let _ = write!(
                out,
                ",afftfilt=real='hypot(re,im)':imag=0:win_size={fft}:overlap={overlap}"
            );
        }
        _ => unreachable!(),
    }
    if mix {
        let amount = a.p(0);
        let gain = |factor: &str| {
            let expr = format!("val(ch)*({factor})");
            if a.stereo { format!("aeval=exprs='{expr}|{expr}':c=stereo") }
            else { format!("aeval=exprs='{expr}':c=mono") }
        };
        write!(out, ",{}[mod{id}];[dry{id}]{}[direct{id}];[direct{id}][mod{id}]amix=inputs=2:duration=first:normalize=0",
            gain(&format!("({amount})/100")), gain(&format!("1-({amount})/100"))).unwrap();
    }
}
