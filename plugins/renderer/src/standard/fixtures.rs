use serde_json::json;
use svvm_core::document::ClipEffect;
use svvm_core::standard::{ENTRIES, Effect, grading, stop_text};

pub fn for_each_variant(cube: &str, mut run: impl FnMut(Effect, ClipEffect, usize)) {
    for entry in ENTRIES.iter() {
        let variants = match entry.name.as_str() {
            "DisplacementMapEffect" => 4,
            "ChromaKeyEffect2" | "NoiseColorShiftEffect" | "NoiseDisplacementMapEffect" => 3,
            "GradientMapEffect" | "GradientEffect" | "MeshDeformationEffect" | "RotateEffect" | "CameraFovEffect" => 2,
            _ => 1,
        };
        for variant in 0..variants {
            let mut effect = entry.create();
            match entry.name.as_str() {
            "HlslPixelShaderCodeEffect" => effect.text = "float4 main() { float4 color = InputTexture.Sample(InputSampler, uv.xy); return float4(1.0-color.r, color.g, value0, color.a); }".into(),
            grading::ID => effect.text = cube.to_owned(),
            "Audio.PitchEffect" => effect.values[1]=125.,
            "Audio.TimeStretchEffect" | "Audio.PlaybackRateEffect" => effect.values[0]=80.,
            "ParticleOutputEffect" => effect.values[2] = 0.3,
            "MotionTrackingEffect" => effect.text = json!({"Rects":[{"Left":0,"Top":1,"Right":10,"Bottom":10},{"Left":3,"Top":2,"Right":14,"Bottom":15}]}).to_string(),
            "MeshDeformationEffect"=>effect.values[1]=3.,
            "RandomDuplicatorEffect"=>{effect.values[0]=3.;effect.values[1]=10.;},
            "DrawLazyEffectEffect" => effect.values.fill(1.),
            "ZoomEffect" => {effect.values[0]=150.;effect.values[3]=1.;},
            "RotateEffect"=>effect.values[2]=30.,
            "DrawPositionEffect"|"ArcBendEffect"|"InOutMoveEffect"|"HightlightsAndShadowsEffect"=>effect.values[0]=10.,
            "NoiseDisplacementMapEffect"|"NoiseColorShiftEffect"|"DisplacementMapEffect"=>effect.values[1]=5.,
            "BackgroundImageEffect"=>effect.values[5]=3.,
            "TextureEffect"=>effect.values[6]=1.,
            _=>{}
        }
            match entry.name.as_str() {
                "ChromaKeyEffect2" => effect.values[0] = (variant + 2) as f32,
                "DisplacementMapEffect" => {
                    effect.values[0] = (variant % 3) as f32;
                    effect.values[6] = (variant == 3) as u8 as f32;
                    if variant == 1 {
                        effect.values[1] = 0.;
                        effect.values[7] = 125.;
                        effect.values[12] = 2.;
                    }
                    if variant == 2 {
                        effect.values[1] = 0.;
                        effect.values[11] = 15.;
                    }
                }
                "NoiseColorShiftEffect" | "NoiseDisplacementMapEffect" => {
                    effect.values[0] = variant as f32;
                    if variant == 1 {
                        effect.values[1] = 125.;
                        effect.values[2] = 100.;
                    }
                }
                "GradientMapEffect" if variant == 1 => {
                    effect.map_stops = stop_text(&[(0.,0xff000000), (0.5,0xff00ff00), (1.,0xffffffff)]);
                    effect.values[1] = 3.;
                }
                "GradientEffect" if variant == 1 => {
                    effect.text =
                        stop_text(&[(0., 0xff000000), (0.3, 0x8800ff00), (0.7, 0xffff0000), (1., 0xffffffff)]);
                }
                "MeshDeformationEffect" if variant == 1 => {
                    effect.mesh_size = Some([3, 3]);
                    effect.values = vec![0.; 19];
                    effect.values[9] = 3.;
                    effect.values[18] = 2.;
                }
                "RotateEffect" => {
                    effect.values[0] = 20.;
                    effect.values[3] = variant as f32;
                }
                "CameraFovEffect" => {
                    effect.values[0] = variant as f32;
                    effect.values[1] = 2.;
                }
                "CameraPositionEffect" => effect.values[0] = 2.,
                "CameraLookAtEffect" => effect.values[3] = 8.,
                _ => {}
            }
            let mut source = ClipEffect::Standard(Box::new(effect.clone()));
            if matches!(entry.spec.id, grading::ID | "FlangerEffect" | "AutoWahEffect" | "PhaserEffect" | "WahWahEffect" | "RobotEffect") {
                source.set_channel(0, [(0,100.),(3,0.)].map(|(frame,value)| svvm_core::animation::Keyframe {
                    frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear
                }).into());
            }
            run(effect, source, variant);
        }
    }
}
