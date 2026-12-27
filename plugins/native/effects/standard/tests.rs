use super::*;
use crate::{document::ClipKind, ymmp_effects};
use serde_json::json;
use svvm_renderer::standard::fixtures;

#[test]
fn every_standard_effect_roundtrips_through_ymmp() {
    let mut failures = Vec::new();
    fixtures::for_each_variant("it's [赤],blue.cube", |effect, source, _| {
        let entry = effect.entry;
        let encoded = ymmp_effects::encode_for_clip(std::slice::from_ref(&source), "standard test", 0, 3, &[], 25);
        match encoded {
            result if matches!(entry.spec.id, grading::ID | "MotionTrailEffect" | "ComicBalloonEffect" | "StripePatternEffect") => {
                let error = result.expect_err("SVVM-only effect has no YMMP equivalent");
                assert!(error.contains(entry.spec.label) && error.contains("YMMP"), "{error}");
            }
            Ok((audio, video)) => {
                let item = json!({"AudioEffects": audio, "VideoEffects": video});
                let namespace = match entry.name.as_str() {
                    "ParticleOutputEffect" => Some("ParticleOutput"),
                    "PageTurnEffect" => Some("PageTurn"),
                    "CameraShakeEffect" => Some("CameraShake"),
                    "GradientMapEffect" => Some("GradientMap.Effect"),
                    _ => None,
                };
                if let Some(ns) = namespace {
                    assert_eq!(item["VideoEffects"][0]["$type"], format!(
                        "YukkuriMovieMaker.Plugin.Community.Effect.Video.{ns}.{}, YukkuriMovieMaker.Plugin.Community", entry.name));
                }
                match ymmp_effects::decode_for_clip(&item, ClipKind::Video, "standard test", 0, 3, 25, &[]) {
                    Ok(decoded) if decoded.len() == 1 && decoded[0] == source => {}
                    Ok(decoded) => {
                        failures.push(format!("{} YMMP roundtrip changed effect: {decoded:?}", entry.name))
                    }
                    Err(error) => failures.push(format!("{} YMMP decode: {error}", entry.name)),
                }
            }
            Err(error) => failures.push(format!("{} YMMP encode: {error}", entry.name)),
        }
    });
    assert!(failures.is_empty(), "standard effect failures:\n{}", failures.join("\n"));
}
