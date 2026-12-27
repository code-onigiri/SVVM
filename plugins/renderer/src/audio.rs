use crate::document::{Clip, ClipAudio, ClipEffect, ClipKind, ClipPlayback, DistortionMode, FadeEasing, Project};
use svvm_core::animation::FadeMode;
use crate::export_range::{FrameRange, scene_frames as timeline_end};
use crate::media_audio::{audio_stream_count, loop_seek, stream_ordinal};
use std::{
    collections::HashMap,
    fmt::Write as _,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
};

mod retime;
pub use retime::retime_for_lipsync;
pub use crate::document::DEFAULT_AUDIO_SAMPLE_RATE as MIX_RATE;

#[derive(Debug)]
pub struct MixCommand {
    command: Command,
    assets: Option<crate::export::TemporaryAssets>,
}

impl MixCommand {
    pub fn into_parts(self) -> (Command, Option<crate::export::TemporaryAssets>) {
        (self.command, self.assets)
    }
}

impl std::ops::Deref for MixCommand {
    type Target = Command;
    fn deref(&self) -> &Command { &self.command }
}

impl std::ops::DerefMut for MixCommand {
    fn deref_mut(&mut self) -> &mut Command { &mut self.command }
}

pub struct Playback {
    player: Child,
    pub meter: crate::meter::Meter,
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.player.kill();
        let _ = self.player.wait();
    }
}

pub fn start_scene_playback(
    project: &Project,
    scene: usize,
    playhead_frame: u64,
    volume: u8,
    speed: u16,
) -> Result<Option<Playback>, String> {
    project.validate()?;
    let Some(mut command) = mix_command(project, scene, playhead_frame)? else {
        return Ok(None);
    };
    let assets = command.assets.take();
    let rate = MIX_RATE.to_string();
    let mut renderer = command
        .args(["-ar", &rate, "-ac", "2", "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start FFmpeg audio mix: {error}"))?;
    let audio = renderer.stdout.take().expect("FFmpeg stdout is piped");
    let mut player = player_command(volume);
    if speed != 100 {
        let mut filter = String::new();
        append_tempo(&mut filter, f64::from(speed) / 100.);
        player.args(["-af", &filter[1..]]);
    }
    match player.args(["-f", "f32le", "-ar", &rate, "-ch_layout", "stereo", "-i", "pipe:0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut player) => {
            let stdin = player.stdin.take().expect("FFplay stdin is piped");
            let (meter, tx) = crate::meter::Meter::new(speed);
            std::thread::spawn(move || {
                if let Err(error) = crate::meter::forward(audio, stdin, tx)
                    && error.kind() != std::io::ErrorKind::BrokenPipe {
                    eprintln!("Preview audio stream: {error}");
                }
                let _ = renderer.wait();
                drop(assets);
            });
            Ok(Some(Playback { player, meter }))
        }
        Err(error) => {
            let _ = renderer.kill();
            let _ = renderer.wait();
            Err(format!("Could not start FFplay audio: {error}"))
        }
    }
}

fn player_command(volume: u8) -> Command {
    let mut player = Command::new("ffplay");
    player.args(["-hide_banner", "-loglevel", "error", "-nodisp", "-autoexit", "-volume"])
        .arg(volume.to_string());
    player
}

pub fn audition_wav(project: &Project, scene: usize, range: FrameRange) -> Result<std::fs::File, String> {
    let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("cue.wav"))?;
    let path = dir.0.join("cue.wav");
    let mut cmd = wav_command(project, scene, Some(range))?;
    let output = cmd.arg(&path).output().map_err(|e| e.to_string())?;
    if !output.status.success() { return Err(String::from_utf8_lossy(&output.stderr).into_owned()); }
    std::fs::File::open(path).map_err(|e| e.to_string())
}

pub struct Audition(Child);

impl Audition {
    pub async fn play<F: Future>(
        wav: Result<std::fs::File, String>,
        volume: u8,
        sleep: impl Fn(std::time::Duration) -> F,
    ) -> Result<(), String> {
        let mut player = player_command(volume).args(["-i", "pipe:0"]).stdin(wav?).stdout(Stdio::null())
            .spawn().map(Self).map_err(|error| format!("試聴を開始できません: {error}"))?;
        loop {
            if let Some(status) = player.0.try_wait().map_err(|error| error.to_string())? {
                return if status.success() { Ok(()) } else { Err(format!("試聴に失敗しました: {status}")) };
            }
            sleep(std::time::Duration::from_millis(80)).await;
        }
    }
}

impl Drop for Audition {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone, Copy)]
struct AncestorAudioEffects<'a> {
    bus: usize,
    clip: &'a Clip,
    duration: f64,
    source_duration: f64,
    playback: ClipPlayback,
    elapsed: f64,
    start_delay: f64,
    reverse: bool,
    loop_duration: f64,
    loop_seek: f64,
    scene: &'a Project,
    track_volume: f64,
    track_audio: crate::document::TrackAudio,
}

struct AudioInput<'a> {
    source: &'a str,
    stream: usize,
    seek: f64,
    start: f64,
    duration: f64,
    elapsed: f64,
    clip_duration: f64,
    clip: &'a Clip,
    track_volume: f64,
    track_audio: crate::document::TrackAudio,
    track_id: u64,
    scene_index: usize,
    ancestor_effects: Option<Arc<Vec<AncestorAudioEffects<'a>>>>,
    scene: &'a Project,
}

pub(crate) fn needs_stereo(clip: &Clip) -> bool {
    clip.sound.pan != 0. || !clip.pan_keyframes.is_empty() || clip.effects.iter().any(ClipEffect::needs_stereo)
}

fn sample_frame(scene: &Project, start_frame: u64, elapsed_samples: f64) -> String {
    format!("({start_frame}+(n+({elapsed_samples:.0}))*{}/{}/{MIX_RATE})", scene.frame_rate_num, scene.frame_rate_den)
}

// Apply item controls after the item's own effects, including on a mixed scene bus.
pub(crate) fn append_clip_sound(chain: &mut String, clip: &Clip, scene: &Project, duration: f64, elapsed: f64, track_volume: f64) {
    let elapsed_samples = (elapsed * f64::from(MIX_RATE)).round();
    let (fade_in, fade_out) = (clip.fade.in_seconds, clip.fade.out_seconds);
    if fade_in > 0. || fade_out > 0. {
        let samples = (duration * f64::from(MIX_RATE)).round();
        let fade_in_samples = (f64::from(fade_in) * f64::from(MIX_RATE)).round();
        let fade_out_samples = (f64::from(fade_out) * f64::from(MIX_RATE)).round();
        let exact_samples = |seconds: f32, samples: f64| f64::from(seconds) * f64::from(MIX_RATE) == samples;
        let simple = elapsed_samples == 0.
            && clip.playback == ClipPlayback::default()
            && clip.echo.repeats() == 0
            && !clip.effects.iter().filter_map(ClipEffect::active)
                .any(|effect| matches!(effect.base(), ClipEffect::Standard(data) if data.entry.audio()))
            && exact_samples(fade_in, fade_in_samples)
            && exact_samples(fade_out, fade_out_samples)
            && fade_in_samples + fade_out_samples <= samples;
        if simple {
            if fade_in > 0. {
                write!(chain, ",afade=t=in:ss=0:ns={fade_in_samples:.0}").unwrap();
            }
            if fade_out > 0. {
                write!(chain, ",afade=t=out:ss={:.0}:ns={fade_out_samples:.0}", samples - fade_out_samples).unwrap();
            }
        } else {
            let remaining = samples - elapsed_samples;
            let incoming = if fade_in == 0. { "1".into() } else {
                format!("(n+({elapsed_samples:.0}))/{:e}", f64::from(fade_in) * f64::from(MIX_RATE))
            };
            let outgoing = if fade_out == 0. { "1".into() } else {
                format!("(({remaining:.0})-n)/{:e}", f64::from(fade_out) * f64::from(MIX_RATE))
            };
            write!(chain, ",aeval=exprs='val(ch)*clip(min({incoming},{outgoing}),0,1)':c=same").unwrap();
        }
    }
    let mut gain = track_volume / 100.;
    if clip.volume_keyframes.is_empty() {
        gain *= f64::from(clip.sound.volume) / 100.;
    }
    if gain != 1. { write!(chain, ",volume={gain}").unwrap(); }
    if clip.pan_keyframes.is_empty() && clip.sound.pan != 0. {
        let pan = f64::from(clip.sound.pan) / 100.;
        write!(chain, ",pan=stereo|c0={}*c0|c1={}*c1", (1.-pan).min(1.), (1.+pan).min(1.)).unwrap();
    }
    if clip.volume_keyframes.is_empty() && clip.pan_keyframes.is_empty() { return; }
    let frame = sample_frame(scene, clip.start_frame, elapsed_samples);
    chain.push_str(",aeval=exprs='val(ch)");
    if !clip.volume_keyframes.is_empty() {
        let volume = crate::export::keyframes_expression_at_frame(&clip.volume_keyframes, &frame);
        write!(chain, "*clip({volume},0,10000)/100").unwrap();
    }
    if !clip.pan_keyframes.is_empty() {
        let pan = crate::export::keyframes_expression_at_frame(&clip.pan_keyframes, &frame);
        write!(chain, "*clip(1+if(eq(ch,0),-1,1)*({pan})/100,0,1)").unwrap();
    }
    chain.push_str("':c=same");
}

pub(crate) fn append_track_audio(chain: &mut String, audio: crate::document::TrackAudio) {
    for (hz, db, filter) in [(100., audio.bass_db, "lowshelf"), (1000., audio.mid_db, "equalizer"), (10_000., audio.treble_db, "highshelf")] {
        if db != 0. {
            let kind = if filter == "equalizer" { "t=q:w=1" } else { "t=s:w=0.7" };
            write!(chain, ",{filter}=f={hz}:{kind}:g={db}:r=f64").unwrap();
        }
    }
    if audio.compressor_ratio > 1. {
        let threshold = 10.0_f64.powf(f64::from(audio.compressor_threshold_db) / 20.0);
        write!(chain, ",acompressor=threshold={threshold}:ratio={}:attack=20:release=250:makeup=1",
            audio.compressor_ratio).unwrap();
    }
}
fn append_track_duck(filters: &mut Vec<String>, target: &str, source: &str, output: &str, duration: f64, amount_db: f32) {
    let padded = format!("{output}_detector");
    let ratio = 1. + f64::from(amount_db) / 3.;
    filters.push(format!("[{source}]apad=pad_dur={duration:.9},atrim=duration={duration:.9}[{padded}]"));
    filters.push(format!("[{target}][{padded}]sidechaincompress=threshold=0.01:ratio={ratio}:attack=15:release=250:makeup=1[{output}]"));
}
pub fn append_loop_seek(chain: &mut String, seek: f64, sample_rate: u32) {
    // Input-side -ss can discard the beginning of later WAV repeats.
    // ponytail: decode to the first offset; use separate first-pass input if long offsets are slow.
    let samples = (seek * f64::from(sample_rate)).round();
    write!(chain, ",atrim=start_sample={samples:.0},asetpts=N/SR/TB")
        .expect("infallible String write");
}
pub fn append_reverse_audio(
    chain: &mut String,
    source: &Path,
    seek: f64,
    looped: bool,
    duration: f64,
    sample_rate: u32,
) -> Result<(), String> {
    if !seek.is_finite() || seek < 0. || !duration.is_finite() || duration < 0. || sample_rate == 0 {
        return Err("Invalid reverse audio range".into());
    }
    let period = crate::media_audio::duration(source)?;
    let period_samples = (period * f64::from(sample_rate)).round() as u64;
    if period_samples == 0 {
        return Err(format!("{} has no usable audio duration", source.display()));
    }
    let count = (duration * f64::from(sample_rate)).round() as u64;
    let mut offset = (seek * f64::from(sample_rate)).round() as u64;
    if looped { offset %= period_samples; }
    let end = period_samples.saturating_sub(offset);
    // ponytail: areverse buffers the requested span (one period for a wrap).
    // Use disk-backed chunks for long recordings.
    if looped && count > end {
        write!(chain, ",atrim=end_sample={period_samples},asetpts=PTS-STARTPTS,areverse,aloop=loop=-1:size={period_samples},atrim=start_sample={offset}:end_sample={}", offset.saturating_add(count))
            .expect("infallible String write");
    } else {
        let start = end.saturating_sub(count);
        write!(chain, ",atrim=start_sample={start}:end_sample={end},asetpts=PTS-STARTPTS,areverse")
            .expect("infallible String write");
    }
    chain.push_str(",asetpts=N/SR/TB");
    Ok(())
}

// In source time, before speed conversion and item effects. Doubling the
// delay each pass produces 1 + a*z + a²*z² + ... without one buffer per tap.
pub(crate) fn append_echo(chain: &mut String, echo: crate::document::ClipEcho) {
    let repeats = echo.repeats();
    if repeats == 0 { return; }
    let delay = (f64::from(echo.interval) * f64::from(MIX_RATE)).round().max(1.) as u64;
    let mut level = f64::from(echo.attenuation) / 100.;
    let mut step = 1;
    while step <= repeats {
        let samples = delay * u64::from(step);
        // The dry branch already carries step - 1 delays. Extend it only
        // to the requested end, not to the next power of two.
        let padding = delay * u64::from(step.min(repeats + 1 - step));
        write!(chain, ",asplit[echo_dry][echo_wet];[echo_wet]adelay={samples}S:all=1,volume={level:.12}[echo_repeat];\
            [echo_dry]apad=pad_len={padding}[echo_end];\
            [echo_end][echo_repeat]amix=inputs=2:duration=first:normalize=0,asetpts=N/SR/TB").unwrap();
        level *= level;
        step *= 2;
    }
}

pub fn append_playback_filter(chain: &mut String, playback: ClipPlayback, sample_rate: u32) {
    let mut rate = playback.rate();
    if rate == 1. { return; }
    if rate == 0. {
        chain.push_str(",volume=0");
    } else if playback.preserve_pitch && rate > 16. {
        // ponytail: cascading atempo drops the entire tail once it is shorter
        // than its analysis window. At extreme speeds retain 4 ms grains;
        // use a streaming overlap-add processor for smoother joins.
        let stride = rate.floor();
        if rate != stride { append_tempo(chain, rate / stride); }
        write!(chain, ",asetnsamples=n={}:p=0,aselect='not(mod(n,{stride}))',asetpts=N/SR/TB", sample_rate / 250).unwrap();
    } else if playback.preserve_pitch {
        append_tempo(chain, rate);
    } else {
        // Keep resampling ratios bounded so the low-pass kernel and intermediate
        // audio buffers stay small even at 1000x speed.
        loop {
            let factor = rate.clamp(0.25, 4.);
            let hz = (factor * f64::from(sample_rate)).round() as u32;
            write!(chain, ",asetrate={hz},aresample={sample_rate}").unwrap();
            if rate == factor { break; }
            rate /= factor;
        }
    }
}

pub(crate) fn append_tempo(chain: &mut String, mut rate: f64) {
    while rate > 2. {
        chain.push_str(",atempo=2");
        rate /= 2.;
    }
    while rate < 0.5 {
        chain.push_str(",atempo=0.5");
        rate *= 2.;
    }
    write!(chain, ",atempo={rate:.9}").expect("infallible String write");
}

// NWaves reads from the delay line before writing, even for a zero interval.
fn delay_samples(ms: f32) -> u64 {
    (f64::from(ms) * f64::from(MIX_RATE) / 1000.0).ceil().max(1.0) as u64
}

pub(crate) fn append_clip_effects(
    chain: &mut String,
    effects: &[ClipEffect],
    clip_duration: f64,
    elapsed: f64,
    stereo: bool,
    scene: &Project,
    start_frame: u64,
) -> Result<(), String> {
    if stereo {
        chain.push_str(",aformat=channel_layouts=stereo");
    }
    let rate = f64::from(MIX_RATE);
    let elapsed = (elapsed * rate).round();
    let total = (clip_duration * rate).round();
    let fade_samples = |seconds: f32| (f64::from(seconds).min(clip_duration) * rate).round().max(1.0);
    for (effect_index, effect) in effects.iter().filter_map(ClipEffect::active).enumerate() {
        if let ClipEffect::Standard(data) = effect.base() {
            crate::standard::audio(chain, effect, data, scene, start_frame, clip_duration, elapsed / rate, stereo, effect_index)?;
            continue;
        }
        let mut biquad = |name, hz: f32, q: f32, options| {
            write!(chain, ",{name}=f={hz}:t=q:w={q}:r=f64{options}").expect("infallible String write");
        };
        match *effect {
            ClipEffect::Animated { .. } if effect.is_audio() => {
                // n restarts at zero after a seek. Keys belong to the owning
                // scene, not to the root timeline or the trimmed media file.
                let frame = sample_frame(scene, start_frame, elapsed);
                let curve = crate::export::keyframes_expression_at_frame(effect.channel(0), &frame);
                let (min, max) = effect.channel_range(0).unwrap();
                let gain = match effect.base() {
                    ClipEffect::Volume { .. } => "ld(9)/100",
                    ClipEffect::Gain { .. } => "if(lte(ld(9),-60),0,pow(10,ld(9)/20))",
                    ClipEffect::Pan { .. } => "min(1,1+if(eq(ch,0),-ld(9),ld(9)))",
                    _ => unreachable!("unsupported animated audio effect"),
                };
                write!(chain, ",aeval=exprs='st(9,clip({curve},{min},{max}));val(ch)*{gain}':c=same").unwrap();
            }
            ClipEffect::Gain { db: -60.0 } => chain.push_str(",volume=0"),
            ClipEffect::Gain { db } if db != 0.0 =>
                write!(chain, ",volume={db}dB").expect("infallible String write"),
            ClipEffect::LowPass { hz, q } => biquad("lowpass", hz, q, ":p=2"),
            ClipEffect::HighPass { hz, q } => biquad("highpass", hz, q, ":p=2"),
            ClipEffect::BandPass { hz, q } => biquad("bandpass", hz, q, ":csg=0"),
            ClipEffect::Notch { hz, q } => biquad("bandreject", hz, q, ""),
            ClipEffect::Peak { hz, q, db } if db != 0.0 =>
                write_eq(chain, "equalizer", hz, "q", q, db),
            ClipEffect::LowShelf { hz, q, db } if db > 0.0 =>
                write_eq(chain, "lowshelf", hz, "s", q, db),
            ClipEffect::HighShelf { hz, q, db } if db > 0.0 =>
                write_eq(chain, "highshelf", hz, "s", q, db),
            ClipEffect::Volume { percent } if percent != 100.0 => {
                write!(chain, ",volume={}", f64::from(percent) / 100.0)
                    .expect("infallible String write");
            }
            ClipEffect::FadeIn { seconds } if elapsed < fade_samples(seconds) => {
                let fade = fade_samples(seconds);
                write!(chain, ",aeval=exprs='val(ch)*clip((n+{elapsed:.0})/{fade:.0},0,1)':c=same")
                    .expect("infallible String write");
            }
            ClipEffect::FadeOut { seconds } => {
                let remaining = total - elapsed;
                let fade = fade_samples(seconds);
                write!(chain, ",aeval=exprs='val(ch)*clip(({remaining:.0}-n)/{fade:.0},0,1)':c=same")
                    .expect("infallible String write");
            }
            ClipEffect::AudioFade { seconds, volume, fade_in, fade_out, easing, mode }
                if seconds > 0.0 && volume != 100.0 && (fade_in || fade_out) => {
                // Unlike the standalone fade, the YMM4 effect can be longer than the clip.
                let span = (f64::from(seconds) * rate).round().max(1.0);
                let position = match (fade_in, fade_out) {
                    (true, true) => format!("min(n+{elapsed:.0},{total:.0}-(n+{elapsed:.0}))"),
                    (true, false) => format!("n+{elapsed:.0}"),
                    (false, _) => format!("{total:.0}-(n+{elapsed:.0})"),
                };
                let floor = f64::from(volume) / 100.0;
                let curve = fade_curve(easing, mode);
                write!(chain, ",aeval=exprs='st(0,clip(({position})/{span:.0},0,1));val(ch)*({floor:.9}+({:.9})*({curve}))':c=same", 1.0 - floor)
                    .expect("infallible String write");
            }
            ClipEffect::Tremolo { strength, hz, depth, index } if strength > 0.0 && depth > 0.0 => {
                let amount = f64::from(strength) * f64::from(depth) / 10_000.0;
                let swing = amount * f64::from(index);
                let bias = 1.0 - amount + swing;
                if swing == 0.0 || hz == 0.0 {
                    write!(chain, ",volume={}", bias + swing).expect("infallible String write");
                } else {
                    let omega = std::f64::consts::TAU * f64::from(hz) / rate;
                    write!(chain, ",aeval=exprs='val(ch)*({bias}+{swing}*cos({omega}*(n+{elapsed:.0})))':c=same")
                        .expect("infallible String write");
                }
            }
            ClipEffect::Vibrato { strength, hz, width_ms } if strength > 0.0 && hz > 0.0 && width_ms > 0.0 => {
                let wet = f64::from(strength) / 100.0;
                let dry = 1.0 - wet;
                let depth = f64::from(width_ms) / 1000.0;
                write!(chain, ",asplit=2[vib{effect_index}dry][vib{effect_index}wet];\
                    [vib{effect_index}wet]vibrato=f={hz}:d={depth}[vib{effect_index}mod];\
                    [vib{effect_index}dry]volume={dry}[vib{effect_index}drygain];\
                    [vib{effect_index}drygain][vib{effect_index}mod]amix=inputs=2:duration=first:normalize=0")
                    .expect("infallible String write");
            }
            ClipEffect::BitCrusher { strength, bits } if strength > 0.0 => {
                let wet = f64::from(strength) / 100.0;
                let levels = 1_u32 << (bits - 1);
                write!(chain, ",aeval=exprs='val(ch)*{}+floor(val(ch)*{levels}+0.5)*{}':c=same",
                    1.0 - wet, wet / f64::from(levels)).expect("infallible String write");
            }
            ClipEffect::Distortion { strength, input_db, output_db, mode } => {
                let input = 10.0_f64.powf(f64::from(input_db) / 20.0);
                let wet = f64::from(strength) / 100.0;
                let output = 10.0_f64.powf(f64::from(output_db) / 20.0) * wet;
                let shape = match mode {
                    DistortionMode::SoftClipping =>
                        "st(1,abs(ld(0)));if(lt(ld(1),1/3),ld(0),if(lt(ld(1),2/3),0.5-pow(2-3*ld(1),2)/6,0.5)*sgn(ld(0)))",
                    DistortionMode::HardClipping => "clip(ld(0),-0.5,0.5)",
                    DistortionMode::Exponential => "sgn(ld(0))*(1-exp(-abs(ld(0))))",
                    DistortionMode::FullWaveRectify => "abs(ld(0))",
                    DistortionMode::HalfWaveRectify => "max(0,ld(0))",
                };
                // As in NWaves, only the wet path applies output gain; both paths apply input gain.
                write!(chain, ",aeval=exprs='st(0,val(ch)*{input});ld(0)*{}+{output}*({shape})':c=same", 1.0 - wet)
                    .expect("infallible String write");
            }
            ClipEffect::Compressor { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db }
            | ClipEffect::Limiter { ratio, threshold_db, makeup_gain_db, attack, release, min_amplitude_db } => {
                // NWaves specifies the 10–90% transition time, not the exponential time constant.
                let coefficient = |seconds| -(-9.0_f64.ln() / (f64::from(seconds) * rate)).exp_m1();
                let (attack, release) = (coefficient(attack), coefficient(release));
                let slope = (1.0 - f64::from(ratio).max(1e-20).recip()).abs();
                let db = 20.0 / std::f64::consts::LN_10;
                // Registers hold amplitude, target reduction and smoothed reduction per channel.
                write!(chain, ",aeval=exprs='st(0,abs(val(ch)));\
                    st(1,max(0,if(gt(ld(0),1e-6),{db}*log(ld(0)),{min_amplitude_db})-({threshold_db}))*{slope});\
                    st(2,ld(2)+(ld(1)-ld(2))*if(gt(ld(1),ld(2)),{attack},{release}));\
                    val(ch)*exp(({makeup_gain_db}-ld(2))/{db})':c=same")
                    .expect("infallible String write");
            }
            ClipEffect::Delay { strength, delay_ms, feedback } if strength > 0.0 && feedback > 0.0 => {
                let delay_samples = delay_samples(delay_ms);
                let echo_gain = f64::from(strength) * f64::from(feedback) / 10_000.0;
                write!(chain, ",asplit=2[delay_dry][delay_wet];[delay_wet]adelay={delay_samples}S:all=1,volume={echo_gain}[delayed];[delay_dry][delayed]amix=inputs=2:duration=first:normalize=0")
                    .expect("infallible String write");
            }
            // MonauralEffect outputs the left channel to both channels, so LRRatio does not alter the mix.
            ClipEffect::Monaural { .. } => chain.push_str(",pan=stereo|c0=c0|c1=c0"),
            ClipEffect::Pan { amount } if amount != 0.0 => {
                write!(chain, ",pan=stereo|c0={}*c0|c1={}*c1", (1.0 - amount).min(1.0), (1.0 + amount).min(1.0))
                    .expect("infallible String write");
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn jump_curve(progress: &str, mode: FadeMode) -> String {
    match mode {
        FadeMode::In => format!("gte({progress},1)"),
        FadeMode::Out => format!("gt({progress},0)"),
        FadeMode::InOut => format!("gte({progress},0.5)"),
        FadeMode::OutIn => format!("(gt({progress},0)+gte({progress},1))/2"),
    }
}

fn fade_curve(easing: FadeEasing, mode: FadeMode) -> String {
    use FadeEasing::*;
    use FadeMode::*;

    if easing == Linear { return "ld(0)".into(); }
    if easing == Jump { return jump_curve("ld(0)", mode); }

    let x = "ld(1)";
    let scalar = match easing {
        Sine => format!("1-cos(PI/2*{x})"),
        Quad => format!("pow({x},2)"),
        Cubic => format!("pow({x},3)"),
        Quart => format!("pow({x},4)"),
        Quint => format!("pow({x},5)"),
        Expo | Circ | Back | Elastic | Bounce => easing_shape(easing, x),
        Linear | Jump => unreachable!(),
    };
    let (input, output) = match mode {
        In => ("ld(0)", "ld(2)"),
        Out => ("1-ld(0)", "1-ld(2)"),
        InOut => ("2*min(ld(0),1-ld(0))", "if(lt(ld(0),0.5),ld(2)/2,1-ld(2)/2)"),
        OutIn => ("abs(2*ld(0)-1)", "if(lt(ld(0),0.5),0.5-ld(2)/2,0.5+ld(2)/2)"),
    };
    format!("st(1,{input});st(2,if(between({x},0,1)*{x}*(1-{x}),{scalar},{x}));{output}")
}

pub(crate) fn easing_shape(easing: FadeEasing, x: &str) -> String {
    use FadeEasing::*;
    match easing {
        Expo => format!("pow(2,10*({x}-1))"),
        Circ => format!("1-sqrt(max(0,1-pow({x},2)))"),
        Back => format!("pow({x},2)*(2.70158*{x}-1.70158)"),
        Elastic => format!("pow({x},2)*((56*{x}-105)*{x}*{x}+60*{x}-10)"),
        Bounce => format!("if(gte({x},7/11),1-7.5625*pow(1-{x},2),\
                           if(gte({x},3/11),0.25-7.5625*pow(5/11-{x},2),\
                           if(gte({x},1/11),0.0625-7.5625*pow(2/11-{x},2),0.015625-7.5625*pow(1/22-{x},2))))"),
        _ => unreachable!("easing_shape only handles non-polynomial easing curves"),
    }
}

fn write_eq(chain: &mut String, filter: &str, hz: f32, width_type: &str, width: f32, db: f32) {
    write!(chain, ",{filter}=f={hz}:t={width_type}:w={width}:g={db}:r=f64")
        .expect("infallible String write");
}

pub fn mix_command(project: &Project, scene: usize, playhead_frame: u64) -> Result<Option<MixCommand>, String> {
    build_mix_command(project, scene, playhead_frame, false, None)
}

pub fn wav_command(project: &Project, scene: usize, range: Option<FrameRange>) -> Result<MixCommand, String> {
    let start = if let Some(range) = range {
        let root = project.scene(scene).ok_or_else(|| format!("Scene index {scene} is out of range"))?;
        range.validate(timeline_end(root))?.start
    } else {
        0
    };
    build_mix_command(project, scene, start, true, range)?.ok_or_else(|| "Scene has no timeline".into())
}

fn build_mix_command(
    project: &Project,
    scene: usize,
    playhead_frame: u64,
    strict: bool,
    range: Option<FrameRange>,
) -> Result<Option<MixCommand>, String> {
    let mut grouped = crate::scene_render::audio_groups(project)?;
    let assets = retime::prepare(&mut grouped, scene, playhead_frame, range, strict)?;
    Ok(mix(&grouped, scene, playhead_frame, strict, range)?.map(|command| MixCommand { command, assets }))
}

fn mix(
    project: &Project,
    scene: usize,
    playhead_frame: u64,
    strict: bool,
    range: Option<FrameRange>,
) -> Result<Option<Command>, String> {

    let Some(root) = project.scene(scene) else {
        return if strict { Err(format!("Scene index {scene} is out of range")) } else { Ok(None) };
    };
    let playhead = seconds(playhead_frame, root);
    let range_end = range.map_or_else(|| timeline_end(root), |range| range.end);
    let remaining_frames = range_end.saturating_sub(playhead_frame);
    let remaining = seconds(remaining_frames, root);
    if remaining_frames == 0 || remaining <= 0.0 {
        return Ok(None);
    }

    let mut inputs = Vec::new();
    // Scene echoes need earlier child clips even if they end before the seek.
    let mut history = 0.;
    if playhead > 0. {
        for timeline in std::iter::once(project).chain(&project.additional_scenes) {
            let tail = timeline.tracks.iter().filter(|t| t.visible && !t.muted).flat_map(|t| &t.clips)
                .filter(|c| c.scene_ref.is_some() && !c.hidden).map(|c| c.echo.tail()).fold(0., f64::max);
            history += tail;
        }
    }
    let mix_start = (playhead - history).max(0.);
    collect_audio(project, scene, mix_start, playhead + remaining, &mut inputs, strict)?;
    if inputs.is_empty() && !strict {
        return Ok(None);
    }
    let stereo = strict || inputs.iter().any(|input| needs_stereo(input.clip)
        || input.ancestor_effects.as_ref().is_some_and(|effects| effects.iter().any(|bus| needs_stereo(bus.clip))));
    let output_rate = if strict { root.audio_sample_rate } else { MIX_RATE };
    let sample_count = strict.then(|| FrameRange { start: playhead_frame, end: range_end }.samples(root, output_rate)
        .map(|samples| samples.end - samples.start)).transpose()?;

    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if inputs.is_empty() {
        command.args(["-f", "lavfi", "-i"]);
        command.arg(format!("anullsrc=r={output_rate}:cl=stereo"));
        if let Some(samples) = sample_count {
            command.args(["-af", &format!("atrim=end_sample={samples}")]);
        }
    } else {
        for input in &inputs {
            if input.clip.playback.percent > 0. {
                if input.clip.playback.looped {
                    command.args(["-stream_loop", "-1"]);
                } else if input.seek > 0.0 {
                    command.args(["-ss", &input.seek.to_string()]);
                }
            }
            command.args(["-i", input.source]);
        }
        let mut labels = Vec::new();
        let mut track_members = std::collections::BTreeMap::<(usize, u64), (crate::document::TrackAudio, Vec<String>)>::new();
        let mut buses = std::collections::BTreeMap::new();
        let mut filters = Vec::with_capacity(inputs.len() + 1);
        // Tap speech after clip gain and timing, before it is mixed with music or sound effects.
        let mut detectors = std::collections::BTreeMap::<usize, Vec<String>>::new();
        for input in &inputs {
            if input.track_audio.duck_voices && input.ancestor_effects.is_none() {
                detectors.entry(input.scene_index).or_default();
            }
        }
        for (index, input) in inputs.iter().enumerate() {
            let offset = (input.start * f64::from(MIX_RATE)).round() as i64;
            let mut chain = format!("[{index}:a:{}]asetpts=PTS-STARTPTS,aresample={MIX_RATE}", input.stream);
            if input.clip.playback.percent < 0. {
                append_reverse_audio(&mut chain, Path::new(input.source), input.seek, input.clip.playback.looped,
                    input.duration * input.clip.playback.rate(), MIX_RATE)?;
            } else if input.clip.playback.looped {
                append_loop_seek(&mut chain, input.seek, MIX_RATE);
            }
            append_echo(&mut chain, input.clip.echo);
            append_playback_filter(&mut chain, input.clip.playback, MIX_RATE);
            write!(chain, ",atrim=duration={:.9}", input.duration)
                .expect("infallible String write");
            append_clip_effects(
                &mut chain, &input.clip.effects, input.clip_duration, input.elapsed, stereo,
                input.scene, input.clip.start_frame,
            )?;
            let mut parent = None;
            if let Some(ancestors) = &input.ancestor_effects {
                for ancestor in ancestors.iter() {
                    buses.entry(ancestor.bus).or_insert_with(|| (*ancestor, parent, Vec::<String>::new()));
                    parent = Some(ancestor.bus);
                }
            }
            if let Some(id) = parent {
                buses.get_mut(&id).unwrap().2.push(format!("[a{index}]"));
            } else {
                track_members.entry((input.scene_index, input.track_id)).or_insert_with(|| (input.track_audio, Vec::new())).1.push(format!("[a{index}]"));
            }
            if input.clip.effects.iter()
                .filter_map(ClipEffect::active).any(|e|matches!(e.base(),ClipEffect::Standard(d) if d.entry.audio())) {
                write!(chain, ",atrim=duration={:.9}", input.duration).unwrap();
            }
            append_clip_sound(&mut chain, input.clip, input.scene, input.clip_duration, input.elapsed, input.track_volume);
            if offset < 0 {
                write!(chain, ",atrim=start_sample={},asetpts=PTS-STARTPTS", offset.unsigned_abs())
                    .expect("infallible String write");
            } else if offset > 0 {
                write!(chain, ",adelay={offset}S:all=1").expect("infallible String write");
            }
            if input.clip.voice.is_some() && !input.track_audio.duck_voices
                && input.ancestor_effects.is_none()
                && let Some(voices) = detectors.get_mut(&input.scene_index)
            {
                write!(chain, ",asplit=2[speech{index}]").unwrap();
                voices.push(format!("[speech{index}]"));
            }
            filters.push(format!("{chain}[a{index}]"));
        }
        // Process each bus once, after mixing its members. Children always get a later ID.
        while let Some((id, (bus, parent, members))) = buses.pop_last() {
            let mut chain = format!("{}amix=inputs={}:duration=longest:normalize=0", members.concat(), members.len());
            let delay = (bus.start_delay * f64::from(MIX_RATE)).round() as u64;
            let elapsed = bus.elapsed;
            if bus.reverse {
                write!(chain, ",apad=pad_dur={:.9},atrim=duration={:.9},areverse",
                    bus.source_duration, bus.source_duration).unwrap();
                if bus.loop_duration > 0. {
                    let period = (bus.loop_duration * f64::from(MIX_RATE)).round() as u64;
                    let seek = (bus.loop_seek * f64::from(MIX_RATE)).round() as u64;
                    write!(chain, ",aloop=loop=-1:size={period},atrim=start_sample={seek},asetpts=N/SR/TB").unwrap();
                }
                if bus.playback.rate() != 1. {
                    append_playback_filter(&mut chain, ClipPlayback {
                        percent: bus.playback.percent.abs(),
                        ..bus.playback
                    }, MIX_RATE);
                }
            } else if bus.playback.rate() != 1. {
                write!(chain, ",atrim=duration={:.9}", (bus.source_duration - elapsed * bus.playback.rate()).max(0.)).unwrap();
                append_playback_filter(&mut chain, bus.playback, MIX_RATE);
            }
            append_echo(&mut chain, bus.clip.echo);
            append_clip_effects(&mut chain, &bus.clip.effects, bus.duration, elapsed, stereo, bus.scene, bus.clip.start_frame)?;
            append_clip_sound(&mut chain, bus.clip, bus.scene, bus.duration, elapsed, bus.track_volume);
            append_track_audio(&mut chain, bus.track_audio);
            write!(chain, ",atrim=duration={:.9}", bus.duration - elapsed).unwrap();
            if delay != 0 { write!(chain, ",adelay={delay}S:all=1").unwrap(); }
            filters.push(format!("{chain}[b{id}]"));
            let target = match parent {
                Some(parent) => &mut buses.get_mut(&parent).unwrap().2,
                None => &mut labels,
            };
            target.push(format!("[b{id}]"));
        }
        let mut duck_targets = Vec::new();
        let mut source_fanout = std::collections::BTreeMap::<(usize, u64), Vec<String>>::new();
        for (&(scene, id), (audio, _)) in &track_members {
            if let Some(source) = audio.duck_from.filter(|source| track_members.contains_key(&(scene, *source))) {
                source_fanout.entry((scene, source)).or_default().push(format!("ducksrc{scene}_{id}"));
                duck_targets.push(((scene, id), audio.duck_amount_db));
            }
        }
        for (scene, voices) in detectors.into_iter().filter(|(_, voices)| !voices.is_empty()) {
            let first = duck_targets.len();
            for (&key, (audio, _)) in track_members.range((scene, 0)..=(scene, u64::MAX)) {
                if audio.duck_voices { duck_targets.push((key, audio.duck_amount_db)); }
            }
            let mut chain = format!("{}amix=inputs={}:duration=longest:normalize=0,asplit={}",
                voices.concat(), voices.len(), duck_targets.len() - first);
            for &((_, id), _) in &duck_targets[first..] {
                write!(chain, "[ducksrc{scene}_{id}]").unwrap();
            }
            filters.push(chain);
        }
        let mut track_labels = std::collections::BTreeMap::new();
        for (key, (audio, members)) in track_members {
            let base = format!("track{}_{}", key.0, key.1);
            let mut chain = format!("{}amix=inputs={}:duration=longest:normalize=0", members.concat(), members.len());
            append_track_audio(&mut chain, audio);
            if let Some(forks) = source_fanout.get(&key) {
                write!(chain, ",asplit={}[{base}]", forks.len() + 1).unwrap();
                for fork in forks { write!(chain, "[{fork}]").unwrap(); }
            } else {
                write!(chain, "[{base}]").unwrap();
            }
            filters.push(chain);
            track_labels.insert(key, base);
        }
        let duck_duration = seconds(range_end, root) - mix_start;
        for (target, amount) in duck_targets {
            let source_label = format!("ducksrc{}_{}", target.0, target.1);
            let target_label = track_labels[&target].clone();
            let ducked = format!("ducked{}_{}", target.0, target.1);
            append_track_duck(&mut filters, &target_label, &source_label, &ducked, duck_duration, amount);
            track_labels.insert(target, ducked);
        }
        labels.extend(track_labels.values().map(|label| format!("[{label}]")));
        let skip = ((playhead - mix_start) * f64::from(MIX_RATE)).round() as u64;
        filters.push(format!(
            "{}amix=inputs={}:duration=longest:normalize=0{}{}{}[mix]",
            labels.concat(), labels.len(),
            if skip == 0 { String::new() } else { format!(",atrim=start_sample={skip},asetpts=PTS-STARTPTS") },
            if output_rate == MIX_RATE { String::new() } else { format!(",aresample={output_rate}") },
            sample_count.map_or_else(String::new, |samples| format!(",apad,atrim=end_sample={samples}"))
        ));
        command.args(["-filter_complex", &filters.join(";"), "-map", "[mix]"]);
    }
    if !strict {
        command.args(["-t", &remaining.to_string()]);
    }
    if strict {
        command.args(["-ar", &output_rate.to_string(), "-ac", "2", "-c:a", "pcm_s16le", "-f", "wav"]);
    }
    Ok(Some(command))
}

struct AudioFile {
    exists: bool,
    streams: Option<usize>,
}

impl AudioFile {
    fn new(path: &Path) -> Self {
        Self { exists: path.is_file(), streams: None }
    }

    fn stream(&mut self, path: &Path, index: usize) -> Result<Option<usize>, String> {
        let count = match self.streams {
            Some(count) => count,
            None => *self.streams.insert(audio_stream_count(path)?),
        };
        Ok(stream_ordinal(count, index))
    }
}

fn collect_audio<'a>(
    project: &'a Project,
    scene_index: usize,
    playhead: f64,
    end: f64,
    inputs: &mut Vec<AudioInput<'a>>,
    strict: bool,
) -> Result<(), String> {
    let mut pending = vec![(
        scene_index,
        0.0,
        playhead,
        end,
        playhead,
        None::<Arc<Vec<AncestorAudioEffects<'a>>>>,
    )];
    let mut next_bus = 0;
    let mut files = HashMap::new();
    let mut durations = HashMap::new();
    while let Some((scene_index, origin, range_start, range_end, scene_playhead, inherited_effects)) = pending.pop() {
        let scene = project.scene(scene_index).expect("validated scene index");
        for track in scene.tracks.iter().filter(|track| track.visible && !track.muted) {
            for clip in &track.clips {
                if clip.hidden {
                    continue;
                }
                if clip.playback.percent == 0. || !matches!(clip.kind, ClipKind::Audio | ClipKind::Video) {
                    continue;
                }
                let clip_start = origin + seconds(clip.start_frame, scene);
                let clip_end = origin + seconds(clip.start_frame.saturating_add(clip.duration_frames), scene);
                let start = clip_start.max(range_start);
                let end = clip_end.min(range_end);
                if end <= start {
                    continue;
                }
                if strict && clip.voice.is_some() && clip.source.is_none() {
                    return Err(format!("音声がありません。再生成してください: {}", clip.name));
                }
                let source_offset = seconds(clip.source_start_frame, scene);
                if let Some(reference) = clip.scene_ref {
                    let reverse = clip.playback.percent < 0.;
                    let child_duration = if reverse || clip.playback.looped {
                        *durations.entry(reference).or_insert_with(|| {
                            let child = project.scene(reference).expect("validated scene reference");
                            seconds(timeline_end(child), child)
                        })
                    } else { 0. };
                    let effects = if reverse || track.volume != 100. || !crate::document::TrackAudio::is_default(&track.audio)
                        || clip.sound != ClipAudio::default() || clip.echo.repeats() > 0
                        || !clip.volume_keyframes.is_empty() || !clip.pan_keyframes.is_empty()
                        || clip.fade.in_seconds > 0. || clip.fade.out_seconds > 0.
                        || clip.playback != ClipPlayback::default()
                        || clip.effects.iter().filter_map(ClipEffect::active).any(ClipEffect::is_audio) {
                        let mut effects = inherited_effects.as_deref().cloned().unwrap_or_default();
                        next_bus += 1;
                        effects.push(AncestorAudioEffects {
                            bus: next_bus,
                            clip,
                            duration: seconds(clip.duration_frames, scene),
                            source_duration: if reverse {
                                if clip.playback.looped { child_duration } else {
                                    ((end - start) * clip.playback.rate())
                                        .min(child_duration - source_offset - (start - clip_start) * clip.playback.rate())
                                }
                            } else {
                                seconds(clip.duration_frames, scene) * clip.playback.rate()
                            },
                            playback: clip.playback,
                            elapsed: (scene_playhead - clip_start).max(0.),
                            start_delay: (clip_start - scene_playhead).max(0.),
                            reverse,
                            loop_duration: if reverse && clip.playback.looped { child_duration } else { 0. },
                            loop_seek: if reverse && clip.playback.looped && child_duration > 0. {
                                (source_offset + (scene_playhead - clip_start).max(0.) * clip.playback.rate()).rem_euclid(child_duration)
                            } else { 0. },
                            scene, track_volume: track.volume, track_audio: track.audio,
                        });
                        Some(Arc::new(effects))
                    } else {
                        inherited_effects.clone()
                    };
                    if reverse && clip.playback.looped && child_duration > 0. {
                        pending.push((reference, 0., 0., child_duration, 0., effects));
                    } else if reverse {
                        // Render the selected child interval forwards, then reverse the mixed bus.
                        // The source offset for reverse references is measured back from its end.
                        let high = child_duration - source_offset - (start - clip_start) * clip.playback.rate();
                        let low = child_duration - source_offset - (end - clip_start) * clip.playback.rate();
                        let low = low.max(0.);
                        let high = high.min(child_duration);
                        if high > low {
                            pending.push((reference, start - low, start, start + high - low,
                                start, effects));
                        }
                    } else {
                        let child_start = clip_start + (start - clip_start) * clip.playback.rate();
                        let child_end = clip_start + (end - clip_start) * clip.playback.rate();
                        if clip.playback.looped && child_duration > 0.0 {
                            // Jump to the cycle containing the requested interval instead
                            // of walking every repetition from the start of the clip.
                            let elapsed = child_start - clip_start + source_offset.rem_euclid(child_duration);
                            let mut cycle_origin = child_start - elapsed.rem_euclid(child_duration);
                            while cycle_origin < child_end {
                                let next = cycle_origin + child_duration;
                                if next > child_start {
                                    pending.push((reference, cycle_origin, child_start, child_end,
                                        clip_start + (scene_playhead.max(clip_start) - clip_start) * clip.playback.rate(), effects.clone()));
                                }
                                if next <= cycle_origin { break; }
                                cycle_origin = next;
                            }
                        } else {
                            pending.push((reference, clip_start - source_offset, child_start, child_end,
                                clip_start + (scene_playhead.max(clip_start) - clip_start) * clip.playback.rate(), effects));
                        }
                    }
                    continue;
                }
                let Some(source) = clip.source.as_deref() else {
                    continue;
                };
                let path = Path::new(source);
                let file = files.entry(source).or_insert_with(|| AudioFile::new(path));
                if !file.exists {
                    if strict { return Err(format!("Media file does not exist: {source}")); }
                    continue;
                }
                // Don't cache the preview shortcut: a later clip may select another stream.
                let stream = if !strict && matches!(clip.kind, ClipKind::Audio) && clip.audio_track_index <= 1 {
                    0
                } else if let Some(stream) = file.stream(path, clip.audio_track_index)? {
                    stream
                } else {
                    if strict && matches!(clip.kind, ClipKind::Audio) {
                        return Err(format!("No audio stream in {}", path.display()));
                    }
                    continue;
                };
                // A delayed sample at the playhead can come from before the requested range.
                // Each stacked one-tap delay extends that history by its own interval.
                let start = if start == playhead && start > clip_start {
                    let history = clip.effects.iter().chain(inherited_effects.iter()
                        .flat_map(|parents| parents.iter()).flat_map(|parent| &parent.clip.effects))
                        .filter_map(ClipEffect::active).map(|effect| match effect.base() {
                            // Rebuild delay lines, oscillator phase and rate changes before trimming the requested range.
                            ClipEffect::Standard(d) if d.entry.audio() => (start - clip_start) * f64::from(MIX_RATE),
                            ClipEffect::Delay { strength, delay_ms, feedback } if *strength > 0. && *feedback > 0. =>
                                delay_samples(*delay_ms) as f64,
                            ClipEffect::Compressor { attack, release, .. }
                            | ClipEffect::Limiter { attack, release, .. } =>
                                (f64::from(*attack) + f64::from(*release)) * f64::from(MIX_RATE),
                            _ => 0.,
                        }).sum::<f64>();
                    (start - history / f64::from(MIX_RATE) - clip.echo.tail() / clip.playback.rate()).max(clip_start)
                } else { start };
                let logical_seek = source_offset + (start - clip_start) * clip.playback.rate();
                inputs.push(AudioInput {
                    source,
                    stream,
                    seek: if clip.playback.looped && clip.playback.percent > 0. {
                        loop_seek(Path::new(source), logical_seek)?
                    } else {
                        logical_seek
                    },
                    start: start - scene_playhead,
                    duration: end - start,
                    elapsed: start - clip_start,
                    clip_duration: seconds(clip.duration_frames, scene),
                    clip, track_volume: track.volume, track_audio: track.audio, track_id: track.id, scene_index,
                    ancestor_effects: inherited_effects.clone(),
                    scene,
                });
            }
        }
    }
    Ok(())
}

fn seconds(frames: u64, project: &Project) -> f64 {
    frames as f64 * f64::from(project.frame_rate_den) / f64::from(project.frame_rate_num.max(1))
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Clip, Track, TrackKind};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };


    #[test]
    fn duck_detector_is_padded_and_each_target_gets_its_own_sidechain() {
        let mut filters = Vec::new();
        append_track_duck(&mut filters, "target", "source1", "ducked1", 2.5, 12.);
        append_track_duck(&mut filters, "target2", "source2", "ducked2", 2.5, 6.);
        assert_eq!(filters.len(), 4);
        assert!(filters[0].starts_with("[source1]apad=pad_dur=2.500000000,atrim=duration=2.500000000"));
        assert!(filters[1].contains("[target][ducked1_detector]sidechaincompress"));
        assert!(filters[1].contains("ratio=5"));
        assert!(filters[3].contains("[target2][ducked2_detector]sidechaincompress"));
    }

    #[test]
    fn speech_ducks_multiple_music_tracks_but_not_during_sound_effects() {
        use crate::document::{clip, track};
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("duck.wav")).unwrap();
        let source = dir.0.join("tone.wav");
        assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "aevalsrc=0.2|0.2:s=48000:d=1"]).arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        project.audio_sample_rate = 48000;
        let sound = |id, start, len| Clip { source: Some(source.to_string_lossy().into_owned()),
            ..clip(id, "sound", start, len, ClipKind::Audio) };
        let voice = |id, start, name| Clip {
            voice: Some(serde_json::from_value(serde_json::json!({
                "character":name, "speaker":1, "text":"あ", "spoken_text":"あ"
            })).unwrap()), ..sound(id, start, 10)
        };
        project.tracks = vec![
            track(1, "A", TrackKind::Audio, vec![sound(1, 0, 10), voice(2, 10, "A")]),
            track(2, "B", TrackKind::Audio, vec![voice(3, 20, "B")]),
            track(3, "BGM", TrackKind::Audio, vec![sound(4, 0, 30)]),
            track(4, "BGM2", TrackKind::Audio, vec![sound(5, 0, 30)]),
        ];
        for track in &mut project.tracks[2..] { track.audio.duck_voices = true; }
        let render = |project: &Project| {
            let out = wav_command(project, 0, None).unwrap().args(["-f","s16le","pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            [5, 15, 25].map(|frame: usize| {
                let pos = frame * 1600 * 4;
                i16::from_le_bytes(out.stdout[pos..pos+2].try_into().unwrap())
            })
        };
        let [se, a, b] = render(&project);
        assert!(se > 18000 && a < 11000 && b < 11000 && a > 6200 && b > 6200, "{se} {a} {b}");
        project.tracks.pop();
        project.tracks[0].muted = true;
        let [_, quiet, single] = render(&project);
        assert!(quiet > 6200 && single < 9500);
        project.tracks[1].muted = true;
        assert_eq!(render(&project), [quiet; 3]);
    }

    #[test]
    fn track_eq_and_compression_filters_follow_settings_and_skip_defaults() {
        let mut chain = String::from("anull");
        append_track_audio(&mut chain, crate::document::TrackAudio::default());
        assert_eq!(chain, "anull");
        append_track_audio(&mut chain, crate::document::TrackAudio {
            bass_db: 6., mid_db: -3., treble_db: 2., compressor_ratio: 4.,
            compressor_threshold_db: -18., ..Default::default()
        });
        assert!(chain.contains("lowshelf=f=100"));
        assert!(chain.contains("equalizer=f=1000"));
        assert!(chain.contains("highshelf=f=10000"));
        assert!(chain.contains("acompressor=threshold=") && chain.contains(":ratio=4:attack=20"));
    }

    #[test]
    fn clip_fades_keep_the_minimum_gain_when_the_ramps_overlap() {
        use crate::document::{clip, ClipFade};
        let mut item = clip(1, "faded", 0, 4, ClipKind::Audio);
        for out_seconds in [1., 4.] {
            item.fade = ClipFade { in_seconds: 1., out_seconds };
            let mut chain = String::from("anull");
            append_clip_sound(&mut chain, &item, &Project::sample(), 4., 0., 100.);
            let output = Command::new("ffmpeg").args([
                "-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.5:s=48000:d=4",
                "-af", &chain, "-f", "f32le", "pipe:1",
            ]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            for n in [0, 24000, 43199, 48000, 144000, 168000, 191999] {
                let sample = f32::from_le_bytes(output.stdout[n * 4..n * 4 + 4].try_into().unwrap());
                let t = n as f32 / 48000.;
                let expected = 0.5 * t.min((4. - t) / out_seconds).min(1.);
                assert!((sample - expected).abs() < 1e-6, "{n}: {sample} != {expected}");
            }
        }
    }

    #[test]
    fn pitch_preserving_fast_forward_keeps_sub_window_audio() {
        let mut filters = "anull".to_owned();
        append_playback_filter(&mut filters, ClipPlayback { percent: 100_000., preserve_pitch: true, looped: false }, MIX_RATE);
        let out = Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i","sine=r=48000:d=4:f=500",
            "-af",&filters,"-f","s16le","pipe:1"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let pcm: Vec<_> = out.stdout.chunks_exact(2).map(|s| i16::from_le_bytes([s[0],s[1]])).collect();
        assert_eq!(pcm.len(), 192);
        assert!(pcm[24] > 4000 && pcm[72] < -4000 && pcm[120] > 4000);
    }

    #[test]
    fn item_volume_and_scene_pan_are_sample_accurate_after_seek() {
        use crate::document::{clip, track};
        use svvm_core::animation::{Keyframe, InterpolationMode};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("svvm-item-{}-{nonce}.wav", std::process::id()));
        assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i","aevalsrc=0.25|0.25:s=48000:d=2"])
            .arg(&path).status().unwrap().success());
        let key = |frame, value| Keyframe { frame, value, interpolation: InterpolationMode::Linear };
        let mut audio = clip(1, "volume", 0, 48, ClipKind::Audio);
        audio.source = Some(path.to_string_lossy().into_owned());
        audio.sound.volume = 0.;
        audio.volume_keyframes = vec![key(0, 0.), key(48, 100.)];
        let mut child = Project::sample();
        child.frame_rate_num = 24;
        child.frame_rate_den = 1;
        child.tracks = vec![track(1, "child", TrackKind::Audio, vec![audio])];
        let mut scene = clip(2, "pan", 15, 45, ClipKind::Video);
        scene.scene_ref = Some(1);
        scene.source_start_frame = 15;
        scene.pan_keyframes = vec![key(15, -100.), key(45, 100.)];
        let mut root = Project::sample();
        root.frame_rate_num = 30;
        root.frame_rate_den = 1;
        root.audio_sample_rate = MIX_RATE;
        root.tracks = vec![track(1, "parent", TrackKind::Video, vec![scene])];
        root.additional_scenes = vec![child];
        let render = |mut cmd: MixCommand| {
            let out = cmd.args(["-f", "s16le", "pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        let all = render(wav_command(&root, 0, None).unwrap());
        let seek = render(mix_command(&root, 0, 30).unwrap().unwrap());
        fs::remove_file(path).unwrap();
        let sample = |n: usize| i16::from_le_bytes(all[n*2..n*2+2].try_into().unwrap());
        let rate = MIX_RATE as usize;
        assert_eq!((sample(rate), sample(rate+1)), (2048, 0));
        assert_eq!((sample(2*rate), sample(2*rate+1)), (4096, 4096));
        assert_eq!((sample(3*rate), sample(3*rate+1)), (0, 6144));
        // 400 samples into a frame: volume rises while the left channel falls.
        let t = 400. / f64::from(MIX_RATE);
        assert_eq!(sample(2*rate+800), (4096. * (1.+t) * (1.-2.*t)).round() as i16);
        assert_eq!(&all[4*rate..4*rate+4096], &seek[..4096]);
    }

    #[test]
    fn scene_reference_speed_keeps_child_audio_in_scene_time() {
        use crate::document::{clip, track, TrackKind};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("svvm-scene-speed-{}-{nonce}.wav", std::process::id()));
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.25|0.25:s=48000:d=4"])
            .arg(&path).status().unwrap().success());

        let mut audio = clip(1, "child audio", 0, 4, ClipKind::Audio);
        audio.source = Some(path.to_string_lossy().into_owned());
        let mut child = Project::sample();
        child.frame_rate_num = 1;
        child.frame_rate_den = 1;
        child.tracks = vec![track(1, "child", TrackKind::Audio, vec![audio])];

        let mut reference = clip(2, "fast scene", 0, 2, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.playback = ClipPlayback { percent: 200.0, preserve_pitch: true, looped: false };
        let mut root = Project::sample();
        root.frame_rate_num = 1;
        root.frame_rate_den = 1;
        root.audio_sample_rate = MIX_RATE;
        root.tracks = vec![track(1, "parent", TrackKind::Video, vec![reference])];
        root.additional_scenes = vec![child];

        let output = wav_command(&root, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        fs::remove_file(path).unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let samples = output.stdout.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect::<Vec<_>>();
        assert_eq!(samples.len(), (4 * MIX_RATE) as usize);
        assert!(samples[3 * MIX_RATE as usize] > 4_000);
    }

    #[test]
    fn reversed_scene_reference_preserves_child_silence_and_seek_timing() {
        use crate::document::{clip, track, TrackKind};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("svvm-scene-reverse-{}-{nonce}.wav", std::process::id()));
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
            "aevalsrc='0.25*lt(t,1)+0.5*between(t,1,2)|0.25*lt(t,1)+0.5*between(t,1,2)':s=48000:d=3"])
            .arg(&path).status().unwrap().success());

        let mut audio = clip(1, "child audio", 1, 3, ClipKind::Audio);
        audio.source = Some(path.to_string_lossy().into_owned());
        let mut child = Project::sample();
        child.frame_rate_num = 1;
        child.frame_rate_den = 1;
        child.tracks = vec![track(1, "child", TrackKind::Audio, vec![audio])];

        let mut reference = clip(2, "reverse scene", 0, 4, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.playback = ClipPlayback { percent: -100., preserve_pitch: false, looped: false };
        let mut root = Project::sample();
        root.frame_rate_num = 1;
        root.frame_rate_den = 1;
        root.audio_sample_rate = MIX_RATE;
        root.tracks = vec![track(1, "parent", TrackKind::Video, vec![reference])];
        root.additional_scenes = vec![child];

        let render = |mut cmd: MixCommand| {
            let out = cmd.args(["-f", "s16le", "pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        let all = render(wav_command(&root, 0, None).unwrap());
        let seek = render(mix_command(&root, 0, 2).unwrap().unwrap());
        fs::remove_file(path).unwrap();
        let second = MIX_RATE as usize * 4;
        let sample = |i: usize| {
            let n = i * second + second / 2;
            i16::from_le_bytes(all[n..n + 2].try_into().unwrap())
        };
        assert_eq!([sample(0), sample(1), sample(2), sample(3)], [0, 16384, 8192, 0]);
        assert_eq!(&all[2 * second..2 * second + 2048], &seek[..2048]);
    }

    #[test]
    fn animated_volume_pan_gain_match_seek_at_nonzero_start() {
        use svvm_core::animation::{InterpolationMode, Keyframe};
        let mut scene = Project::sample();
        scene.frame_rate_num = 24;
        scene.frame_rate_den = 1;
        let ramp = |mut effect: ClipEffect, a, b| {
            effect.set_channel(0, [(12, a), (36, b)].map(|(frame, value)| Keyframe {
                frame, value, interpolation: InterpolationMode::Linear,
            }).into());
            effect
        };
        let pan = ramp(ClipEffect::Pan { amount: 0. }, -1., 1.);
        assert!(pan.needs_stereo());
        assert!(!pan.clone().with_options(false, String::new()).needs_stereo());
        let effects = [
            ramp(ClipEffect::Volume { percent: 100. }, 50., 100.),
            ramp(ClipEffect::Gain { db: 0. }, -60., 20.),
            pan,
        ];
        let render = |elapsed| {
            let mut chain = String::from("[0:a]anull");
            append_clip_effects(&mut chain, &effects, 1., elapsed, true, &scene, 12).unwrap();
            let output = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i",
                "aevalsrc=0.25|0.25:s=48000:d=1", "-filter_complex", &chain, "-f", "f32le", "pipe:1"])
                .output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            output.stdout.chunks_exact(4).map(|s| f32::from_le_bytes(s.try_into().unwrap())).collect::<Vec<_>>()
        };
        let full = render(0.);
        assert_eq!(full[0], 0.);
        let seek = render(0.75);
        let at = MIX_RATE as usize * 3 / 2;
        assert_eq!(&full[at..at+200], &seek[..200]);
        assert!((seek[0] - 0.109375).abs() < 0.0001 && (seek[1] - 0.21875).abs() < 0.0001);
    }

    #[test]
    fn monaural_and_stacked_delays_preserve_dry_length_and_channel_order() {
        let mut chain = String::from("[0:a]anull");
        append_clip_effects(&mut chain, &[
            ClipEffect::Monaural { ratio: 100. },
            ClipEffect::Delay { strength: 100., delay_ms: 0., feedback: 50. },
            ClipEffect::Delay { strength: 100., delay_ms: 100_000., feedback: 50. },
        ], 0.01, 0., true, &Project::sample(), 0).unwrap();
        let result = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.25|-0.5:s=48000:d=0.01",
                "-filter_complex", &chain, "-f", "s16le", "pipe:1"])
            .output().unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let samples = result.stdout.chunks_exact(2)
            .map(|bytes| i16::from_le_bytes(bytes.try_into().unwrap())).collect::<Vec<_>>();
        assert_eq!(samples.len(), 480 * 2);
        assert_eq!(&samples[..2], &[8192, 8192]);
        assert!(samples[2..].iter().all(|&sample| sample == 12288));
    }

    #[test]
    fn limiter_and_vibrato_run_through_ffmpeg() {
        let mut limiter_chain = String::from("[0:a]anull");
        append_clip_effects(&mut limiter_chain, &[ClipEffect::Limiter {
            ratio: 32., threshold_db: -6., makeup_gain_db: 0., attack: 0.01, release: 1.,
            min_amplitude_db: -120.,
        }], 0.1, 0., false, &Project::sample(), 0).unwrap();
        let limited = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "aevalsrc=1:s=48000:d=0.1",
                "-filter_complex", &limiter_chain, "-f", "f32le", "pipe:1"])
            .output().unwrap();
        assert!(limited.status.success(), "{}", String::from_utf8_lossy(&limited.stderr));
        let samples = limited.stdout.chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap())).collect::<Vec<_>>();
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!(samples.last().is_some_and(|sample| *sample < 0.6));

        let mut vibrato_chain = String::from("[0:a]anull");
        append_clip_effects(&mut vibrato_chain, &[ClipEffect::Vibrato {
            strength: 50., hz: 4., width_ms: 20.,
        }], 0.1, 0., false, &Project::sample(), 0).unwrap();
        let vibrato = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=0.1",
                "-filter_complex", &vibrato_chain, "-f", "f32le", "pipe:1"])
            .output().unwrap();
        assert!(vibrato.status.success(), "{}", String::from_utf8_lossy(&vibrato.stderr));
        assert_eq!(vibrato.stdout.len(), 4800 * 4);
        let samples = vibrato.stdout.chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap())).collect::<Vec<_>>();
        let baseline = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=0.1",
                "-f", "f32le", "pipe:1"])
            .output().unwrap();
        assert!(baseline.status.success());
        let original = baseline.stdout.chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap())).collect::<Vec<_>>();
        assert!(samples.iter().zip(original).any(|(actual, expected)| (actual - expected).abs() > 1e-5));
    }

    #[test]
    fn compressor_reduces_above_threshold_per_channel() {
        let mut chain = String::from("[0:a]anull");
        append_clip_effects(&mut chain, &[ClipEffect::Compressor {
            ratio: 2., threshold_db: -12., makeup_gain_db: 0., attack: 0.03, release: 0.12,
            min_amplitude_db: -120.,
        }], 1., 0., true, &Project::sample(), 0).unwrap();
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.5|0.25:s=48000:d=1",
                "-filter_complex", &chain, "-f", "s16le", "pipe:1"])
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let samples = output.stdout.chunks_exact(2)
            .map(|bytes| i16::from_le_bytes(bytes.try_into().unwrap())).collect::<Vec<_>>();
        assert_eq!(samples.len(), 48_000 * 2);
        assert!((i32::from(samples[samples.len() - 2]) - 11_600).abs() < 120);
        assert!((i32::from(samples[samples.len() - 1]) - 8_192).abs() < 8);
    }

    #[test]
    fn wav_command_rejects_missing_reachable_media_and_keeps_muted_timeline_silent() {
        let mut project = Project::sample();
        project.tracks[5].clips[0].source = Some("/missing/audio.wav".into());
        assert!(wav_command(&project, 0, None).unwrap_err().contains("does not exist"));

        let mut track = project.tracks.swap_remove(5);
        track.muted = true;
        track.clips.truncate(1);
        track.clips[0].start_frame = 0;
        track.clips[0].duration_frames = 4;
        project.tracks = vec![track];
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        project.audio_sample_rate = 44_100;
        let output = wav_command(&project, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout.len(), 4 * 1470 * 2 * 2);
        assert!(output.stdout.iter().all(|&sample| sample == 0));

        project.tracks.clear();
        assert!(wav_command(&project, 0, None).unwrap_err().contains("no timeline"));
        assert!(wav_command(&project, 99, None).is_err());
    }
    #[test]
    fn audio_groups_mix_before_compression_only_when_audio_composite_is_enabled() {
        use crate::document::{clip, track, LayerItem};
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-bus-{}-{nonce}.wav", std::process::id()));
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "aevalsrc=0.2|0.2:s=48000:d=1"])
            .arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.frame_rate_num = 30;
        project.frame_rate_den = 1;
        let member = |id| Clip { source: Some(source.to_string_lossy().into_owned()), ..clip(id, "audio", 0, 30, ClipKind::Audio) };
        let mut group = clip(1, "group", 3, 24, ClipKind::Image);
        group.effects.push(ClipEffect::Compressor { ratio: 4., threshold_db: -12., makeup_gain_db: 0.,
            attack: 0.01, release: 0.12, min_amplitude_db: -120. });
        project.tracks = vec![track(1, "control", TrackKind::Mixed, vec![group]),
            track(2, "member", TrackKind::Audio, vec![member(2)]), track(3, "member", TrackKind::Audio, vec![member(3)])];
        let mut render = |audio_composite: bool| {
            project.tracks[0].clips[0].layer_item = Some(LayerItem::Group { range: 2, group_only: false,
                composite: !audio_composite, audio_composite, center: "ScreenCenter".into() });
            project.validate().unwrap();
            let output = wav_command(&project, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            [1, 15, 29].map(|frame: usize| {
                let start = frame * 1600 * 4;
                i16::from_le_bytes(output.stdout[start..start+2].try_into().unwrap())
            })
        };
        let direct = render(false);
        let bus = render(true);
        project.tracks.push(track(4, "tail", TrackKind::Text, vec![clip(4, "title", 30, 15, ClipKind::Text)]));
        let pcm = |scene, range| {
            let out = wav_command(&project, scene, range).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        let frame = 1600 * 4;
        let full = pcm(0, None);
        assert_eq!(full.len(), 45 * frame);
        assert!(full[30 * frame..].iter().all(|&b| b == 0));
        assert_eq!(pcm(0, Some(FrameRange { start: 30, end: 45 })), &full[30 * frame..]);

        let mut parent = project.copy_layers(0);
        let mut reference = clip(1, "reverse", 0, 45, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.playback.percent = -100.;
        parent.tracks.push(track(1, "child", TrackKind::Video, vec![reference]));
        parent.additional_scenes.push(project);
        let reversed = wav_command(&parent, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(reversed.status.success(), "{}", String::from_utf8_lossy(&reversed.stderr));
        assert_eq!(reversed.stdout.len(), 45 * frame);
        assert!(reversed.stdout[..14 * frame].iter().all(|&b| b == 0));
        assert!(reversed.stdout[16 * frame..].iter().any(|&b| b != 0));
        fs::remove_file(source).unwrap();
        assert_eq!([bus[0], bus[2]], [direct[0], direct[2]]);
        assert!(direct[1] > 12_800 && bus[1] < 11_000 && bus[1] > 8000, "{direct:?} {bus:?}");
    }

    #[test]
    fn source_echo_decays_before_speed_and_survives_seeking_into_a_scene_tail() {
        use crate::document::{clip, track, ClipEcho};
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("echo.wav")).unwrap();
        let source = dir.0.join("pulse.wav");
        assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "aevalsrc=0.25|0.125:s=48000:d=0.04"]).arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.frame_rate_num = 100;
        project.frame_rate_den = 1;
        project.audio_sample_rate = MIX_RATE;
        let mut voice = clip(1, "pulse", 0, 40, ClipKind::Audio);
        voice.source = Some(source.to_string_lossy().into_owned());
        let echo = ClipEcho { enabled: true, interval: 0.1, attenuation: 50. };
        voice.echo = echo;
        voice.playback.percent = 200.;
        project.tracks = vec![track(1, "", TrackKind::Mixed, vec![voice])];
        let render = |p: &Project, start| {
            let range = FrameRange { start, end: 40 };
            let out = wav_command(p, 0, Some(range)).unwrap().args(["-f","s16le","pipe:1"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout
        };
        let sample = |pcm: &[u8], frame: usize| {
            let pos = (frame * 480 + 180) * 4;
            [0,2].map(|i| i16::from_le_bytes(pcm[pos+i..pos+i+2].try_into().unwrap()))
        };
        let pcm = render(&project, 0);
        for n in 0..8 {
            assert_eq!(sample(&pcm, n*5), [8192 >> n,4096 >> n]);
            assert_eq!(sample(&pcm, n*5+3), [0,0]);
        }
        let seek = render(&project, 15);
        assert_eq!(sample(&seek, 0), [1024,512]);
        // Default 40% has six repeats, not seven. Check the last and
        // first silent positions with a clip longer than the source.
        project.tracks[0].clips[0].echo.attenuation = 40.;
        let pcm = render(&project, 0);
        // FFmpeg builds round the last echo by one LSB differently (x86-64 vs Apple silicon).
        let near = |got: [i16; 2]| got.iter().zip([34, 17]).all(|(g, w): (&i16, i16)| g.abs_diff(w) <= 1);
        assert!(near(sample(&pcm, 30)), "{:?}", sample(&pcm, 30));
        assert_eq!(sample(&pcm, 35), [0, 0]);
        let seek = sample(&render(&project, 30), 0);
        assert!(near(seek), "{seek:?}");
        let mut child = project.clone();
        let voice = &mut child.tracks[0].clips[0];
        voice.echo = Default::default();
        voice.playback = Default::default();
        voice.duration_frames = 4;
        let mut reference = clip(2, "scene", 0, 40, ClipKind::Video);
        reference.scene_ref = Some(1);
        reference.echo = echo;
        project.tracks[0].clips = vec![reference];
        project.additional_scenes = vec![child];
        let pcm = render(&project, 0);
        assert_eq!(sample(&pcm, 30), [1024,512]);
        assert!(render(&project, 20) == pcm[20*480*4..]);
        project.width = 32;
        project.height = 32;
        project.additional_scenes[0].width = 32;
        project.additional_scenes[0].height = 32;
        // AAC can filter DC; use a short tone to verify the exported tail.
        assert!(Command::new("ffmpeg").args(["-v","error","-y","-f","lavfi","-i",
            "sine=f=500:r=48000:d=0.04"]).arg(&source).status().unwrap().success());
        let movie = dir.0.join("scene.mp4");
        crate::scene_render::export(&project, 0, &movie,
            crate::export::ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 128 },
            &std::sync::atomic::AtomicBool::new(false), Some(FrameRange { start: 20, end: 40 }), |_| {}).unwrap();
        let decoded = Command::new("ffmpeg").args(["-v","error","-i"]).arg(movie)
            .args(["-ac","2","-ar","48000","-f","s16le","pipe:1"]).output().unwrap();
        assert!(decoded.status.success(), "{}", String::from_utf8_lossy(&decoded.stderr));
        let peak = |frame: usize| decoded.stdout[frame*1920..(frame+1)*1920].chunks_exact(2)
            .map(|s| i16::from_le_bytes([s[0],s[1]]).unsigned_abs()).max().unwrap();
        assert!(peak(11) > 200 && peak(17) < 50);
    }

    #[test]
    fn reverse_stereo_seek_wraps_without_swapping_channels() {
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("reverse.wav")).unwrap();
        let source = dir.0.join("stereo.wav");
        assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
            "aevalsrc=0.5*gte(t\\,0.5)|0.25*lt(t\\,0.5):s=48000:d=1"]).arg(&source).status().unwrap().success());
        let mut project = Project::sample();
        project.frame_rate_num = 4;
        project.frame_rate_den = 1;
        project.tracks.truncate(1);
        let mut clip = crate::document::clip(1, "reversed", 0, 6, ClipKind::Audio);
        clip.source = Some(source.to_string_lossy().into_owned());
        clip.source_start_frame = 1;
        clip.playback = ClipPlayback { percent: -100., looped: true, preserve_pitch: false };
        project.tracks[0].clips = vec![clip];
        let range = FrameRange { start: 2, end: 6 };
        let render = |range| {
            let output = wav_command(&project, 0, range).unwrap().args(["-f","s16le","pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            output.stdout
        };
        let all = render(None);
        let part = render(Some(range));
        let bytes = project.audio_sample_rate as usize;
        assert_eq!(&all[bytes * 2..], part);
        for (frame, expected) in [[16384,0],[0,8192],[0,8192],[16384,0],[16384,0],[0,8192]].into_iter().enumerate() {
            let pos = frame * bytes + 400;
            assert_eq!([0,2].map(|i| i16::from_le_bytes(all[pos+i..pos+i+2].try_into().unwrap())), expected);
        }
    }

    #[test]
    fn audio_mix_keeps_gaps_and_seeks_into_the_original_source() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-audio-{}-{nonce}.wav", std::process::id()));
        let count = MIX_RATE * 4 / 10;
        let mut wav = Vec::with_capacity(44 + (count * 2) as usize);
        wav.extend(b"RIFF");
        wav.extend((36 + count * 2).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend([16, 0, 0, 0, 1, 0, 1, 0]); // PCM, mono
        wav.extend(MIX_RATE.to_le_bytes());
        wav.extend((MIX_RATE * 2).to_le_bytes());
        wav.extend([2, 0, 16, 0]); // block alignment and bit depth
        wav.extend(b"data");
        wav.extend((count * 2).to_le_bytes());
        for value in [1000_i16, 4000, 8000, 12000] {
            for _ in 0..MIX_RATE / 10 {
                wav.extend(value.to_le_bytes());
            }
        }
        fs::write(&source, wav).unwrap();
        let clip = Clip { portrait: None, source_start_frame: 1,
        source: Some(source.to_string_lossy().into_owned()),
        effects: vec![ClipEffect::Gain { db: -6.0 }, ClipEffect::FadeIn { seconds: 0.1 }],
        ..crate::document::clip(1, "Source", 3, 2, ClipKind::Audio) };
        let later = Clip { portrait: None, id: 2,
        start_frame: 6,
        duration_frames: 1,
        source_start_frame: 0,
        ..clip.clone() };
        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![Track {
            id: 1, name: "Audio".into(), kind: TrackKind::Audio, visible: true, muted: false,
            volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![clip, later],
        }];
        let render = |frame| {
            mix_command(&project, 0, frame)
                .unwrap()
                .unwrap()
                .args(["-f", "s16le", "pipe:1"])
                .output()
        };
        let from_gap = render(2);
        let from_middle = render(4);
        let stereo = wav_command(&project, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        let ranged = wav_command(&project, 0, Some(FrameRange::from_inclusive(4, 5).unwrap()))
            .unwrap()
            .args(["-f", "s16le", "pipe:1"])
            .output()
            .unwrap();
        assert!(ranged.status.success(), "{}", String::from_utf8_lossy(&ranged.stderr));
        assert_eq!(ranged.stdout.len(), (2 * (MIX_RATE as usize / 10)) * 4);
        let sample = i16::from_le_bytes(ranged.stdout[100 * 4..100 * 4 + 2].try_into().unwrap());
        assert!(sample > 1500, "sample={sample}");
        let scrub = audition_wav(&project, 0, FrameRange { start: 4, end: 5 }).unwrap();
        let frame = Command::new("ffmpeg").args(["-v","error","-i","pipe:0","-f","s16le","pipe:1"])
            .stdin(scrub).output().unwrap();
        assert!(frame.status.success());
        assert_eq!(frame.stdout.len(), ranged.stdout.len() / 2);
        assert!(frame.stdout == ranged.stdout[..frame.stdout.len()]);
        project.tracks[0].clips.truncate(1);
        let looped = &mut project.tracks[0].clips[0];
        looped.start_frame = 0;
        looped.source_start_frame = 7;
        looped.duration_frames = 3;
        looped.effects.clear();
        looped.playback.looped = true;
        let repeated = mix_command(&project, 0, 0).unwrap().unwrap()
            .args(["-f", "s16le", "pipe:1"]).output().unwrap();
        project.tracks[0].clips[0].effects.push(ClipEffect::Delay {
            strength: 100., delay_ms: 100., feedback: 50.,
        });
        let delayed = mix_command(&project, 0, 1).unwrap().unwrap()
            .args(["-f", "s16le", "pipe:1"]).output().unwrap();
        fs::remove_file(source).unwrap();
        let assert_frames = |output: std::process::Output, expected: &[i16]| {
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            for (frame, &value) in expected.iter().enumerate() {
                let byte = (frame * (MIX_RATE as usize / 10) + 100) * 2;
                let sample = i16::from_le_bytes(output.stdout[byte..byte + 2].try_into().unwrap());
                assert!(sample.abs_diff(value) <= 2, "frame {frame}: {sample} != {value}");
            }
        };
        assert_frames(from_gap.unwrap(), &[0, 40, 4009, 0, 10]);
        assert_frames(from_middle.unwrap(), &[4009, 0, 10]);
        assert_frames(repeated, &[12_000, 1000, 4000]);
        assert_frames(delayed, &[7000, 4500]);
        assert!(stereo.status.success(), "{}", String::from_utf8_lossy(&stereo.stderr));
        let byte = (4 * (MIX_RATE as usize / 10) + 100) * 4;
        let left = i16::from_le_bytes(stereo.stdout[byte..byte + 2].try_into().unwrap());
        let right = i16::from_le_bytes(stereo.stdout[byte + 2..byte + 4].try_into().unwrap());
        assert!(left > 2_000 && left == right, "left={left}, right={right}");
    }
    #[test]
    fn mono_pan_mixes_stereo_with_silent_mono_and_hard_pans_both_ways() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-pan-{}-{nonce}.wav", std::process::id()));
        let silent = std::env::temp_dir().join(format!("svvm-silence-{}-{nonce}.wav", std::process::id()));
        let write_mono = |path: &std::path::Path, sample: i16| {
            let count = MIX_RATE;
            let mut wav = Vec::with_capacity(44 + (count * 2) as usize);
            wav.extend(b"RIFF");
            wav.extend((36 + count * 2).to_le_bytes());
            wav.extend(b"WAVEfmt ");
            wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
            wav.extend(MIX_RATE.to_le_bytes());
            wav.extend((MIX_RATE * 2).to_le_bytes());
            wav.extend([2, 0, 16, 0]);
            wav.extend(b"data");
            wav.extend((count * 2).to_le_bytes());
            for _ in 0..count {
                wav.extend(sample.to_le_bytes());
            }
            fs::write(path, wav).unwrap();
        };
        write_mono(&source, 8000);
        write_mono(&silent, 0);
        let clip = Clip { portrait: None, source: Some(source.to_string_lossy().into_owned()),
        effects: vec![ClipEffect::Pan { amount: -1.0 }],
        ..crate::document::clip(1, "Panned mono", 0, 10, ClipKind::Audio) };
        let silence = Clip { portrait: None, id: 2,
        name: "Silent mono".into(),
        source: Some(silent.to_string_lossy().into_owned()),
        effects: Vec::new(),
        ..clip.clone() };
        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![Track {
            id: 1, name: "Audio".into(), kind: TrackKind::Audio, visible: true, muted: false,
            volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![silence, clip],
        }];

        for (amount, expected_channel) in [(-1.0, 0), (1.0, 1)] {
            project.tracks[0].clips[1].effects = vec![ClipEffect::Pan { amount }];
            let output = mix_command(&project, 0, 0).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let offset = 1000 * 4;
            let left = i16::from_le_bytes(output.stdout[offset..offset + 2].try_into().unwrap());
            let right = i16::from_le_bytes(output.stdout[offset + 2..offset + 4].try_into().unwrap());
            assert!(if expected_channel == 0 { left > 2 && right.abs_diff(0) <= 2 } else { right > 2 && left.abs_diff(0) <= 2 },
                "amount={amount}, left={left}, right={right}");
        }
        fs::remove_file(source).unwrap();
        fs::remove_file(silent).unwrap();
    }


    #[test]
    fn looping_scene_audio_wraps_at_joins_and_honors_source_offset() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-loop-scene-{}-{nonce}.wav", std::process::id()));
        fs::write(&source, b"fixture").unwrap();

        let mut child = Project::sample();
        child.frame_rate_num = 10;
        child.frame_rate_den = 1;
        child.tracks = vec![Track {
            id: 1, name: "Audio".into(), kind: TrackKind::Audio, visible: true, muted: false,
            volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(),
            clips: vec![Clip {
                source: Some(source.to_string_lossy().into_owned()),
                ..crate::document::clip(1, "Scene audio", 0, 10, ClipKind::Audio)
            }],
        }];
        child.additional_scenes.clear();

        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![Track {
            id: 1, name: "Scene".into(), kind: TrackKind::Video, visible: true, muted: false,
            volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(),
            clips: vec![Clip {
                source_start_frame: 13,
                scene_ref: Some(1),
                playback: crate::document::ClipPlayback { looped: true, ..Default::default() },
                ..crate::document::clip(2, "Looped scene", 0, 25, ClipKind::Video)
            }],
        }];
        project.additional_scenes = vec![child];

        let mut inputs = Vec::new();
        collect_audio(&project, 0, 0.0, 2.5, &mut inputs, false).unwrap();
        inputs.sort_by(|a, b| a.start.total_cmp(&b.start));
        assert_eq!(inputs.len(), 3);
        for (input, (start, duration, seek)) in inputs.iter().zip([
            (0.0, 0.7, 0.3),
            (0.7, 1.0, 0.0),
            (1.7, 0.8, 0.0),
        ]) {
            assert!((input.start - start).abs() < 1e-9);
            assert!((input.duration - duration).abs() < 1e-9);
            assert!((input.seek - seek).abs() < 1e-9);
        }
        assert!((inputs[0].start + inputs[0].duration - inputs[1].start).abs() < 1e-9);
        assert!((inputs[1].start + inputs[1].duration - inputs[2].start).abs() < 1e-9);
        inputs.clear();
        collect_audio(&project, 0, 2.1, 2.5, &mut inputs, false).unwrap();
        assert_eq!(inputs.len(), 1);
        assert!((inputs[0].seek - 0.4).abs() < 1e-9);
        assert!((inputs[0].duration - 0.4).abs() < 1e-9);
        fs::remove_file(source).unwrap();
    }

    #[test]
    fn nested_audio_maps_fps_offsets_gaps_trims_and_mute() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-nested-audio-{}-{nonce}.wav", std::process::id()));
        let count = MIX_RATE * 3;
        let mut wav = Vec::with_capacity(44 + (count * 2) as usize);
        wav.extend(b"RIFF");
        wav.extend((36 + count * 2).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
        wav.extend(MIX_RATE.to_le_bytes());
        wav.extend((MIX_RATE * 2).to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend((count * 2).to_le_bytes());
        for value in [1000_i16, 4000, 8000, 12000, 1000, 4000, 8000, 12000, 1000, 4000, 8000, 12000] {
            for _ in 0..MIX_RATE / 4 {
                wav.extend(value.to_le_bytes());
            }
        }
        fs::write(&source, wav).unwrap();

        let audio = Clip { portrait: None, source: Some(source.to_string_lossy().into_owned()),
        ..crate::document::clip(1, "Nested audio", 0, 36, ClipKind::Audio) };
        let muted_audio = Clip { portrait: None, id: 2, ..audio.clone() };
        let mut child = Project::sample();
        child.frame_rate_num = 12;
        child.frame_rate_den = 1;
        child.tracks = vec![
            Track { id: 1, name: "Audio".into(), kind: TrackKind::Audio, visible: true, muted: false, volume: 50.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![audio] },
            Track { id: 2, name: "Muted".into(), kind: TrackKind::Audio, visible: true, muted: true, volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![muted_audio] },
        ];
        let reference = Clip { portrait: None, source_start_frame: 12,
        sound: crate::document::ClipAudio { volume: 50.0, pan: -50.0 },
        scene_ref: Some(1),
        ..crate::document::clip(3, "Scene", 24, 48, ClipKind::Video) };
        let mut project = Project::sample();
        project.frame_rate_num = 24;
        project.frame_rate_den = 1;
        project.tracks = vec![Track {
            id: 1, name: "Scenes".into(), kind: TrackKind::Video, visible: true, muted: false,
            volume: 50.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![reference],
        }];
        project.additional_scenes = vec![child];

        let (duration, waveform) = crate::waveform::scene_peaks(&project, 0, 12).unwrap().unwrap();
        assert_eq!(duration, 3.0);
        assert_eq!(&waveform[..3], &[0.0; 3]);
        assert!(waveform[4] > 0.01);
        let output = mix_command(&project, 0, 0).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        let seek = mix_command(&project, 0, 42).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        let wav = wav_command(&project, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        project.tracks[0].clips[0].effects = vec![ClipEffect::Volume { percent: 50.0 }];
        let inherited_volume = wav_command(&project, 0, None).unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        project.tracks[0].clips[0].effects = vec![ClipEffect::FadeIn { seconds: 2.0 }];
        let inherited_fade_seek = mix_command(&project, 0, 42).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        let mut volume = ClipEffect::Volume { percent: 100. };
        volume.set_channel(0, [(24, 0.), (72, 100.)].map(|(frame, value)| svvm_core::animation::Keyframe {
            frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
        }).into());
        project.tracks[0].clips[0].effects = vec![volume];
        let curve_seek = mix_command(&project, 0, 42).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(curve_seek.status.success(), "{}", String::from_utf8_lossy(&curve_seek.stderr));
        assert_eq!(&curve_seek.stdout[..100], &inherited_fade_seek.stdout[..100]);
        project.tracks[0].clips[0].effects.clear();
        let fade = crate::document::ClipFade { in_seconds: 2.0, out_seconds: 2.0 };
        project.tracks[0].clips[0].fade = fade;
        project.additional_scenes[0].tracks[0].clips[0].fade = fade;
        let faded_seek = mix_command(&project, 0, 42).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        project.tracks[0].muted = true;
        assert!(mix_command(&project, 0, 0).unwrap().is_none());
        assert!(crate::waveform::scene_peaks(&project, 0, 12).unwrap().is_none());
        let _ = fs::remove_file(source);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(wav.status.success(), "{}", String::from_utf8_lossy(&wav.stderr));
        assert!(inherited_volume.status.success(), "{}", String::from_utf8_lossy(&inherited_volume.stderr));
        assert!(inherited_fade_seek.status.success(), "{}", String::from_utf8_lossy(&inherited_fade_seek.stderr));
        let byte = ((1.1 * f64::from(MIX_RATE)) as usize) * 4;
        let left = i16::from_le_bytes(wav.stdout[byte..byte + 2].try_into().unwrap());
        let right = i16::from_le_bytes(wav.stdout[byte + 2..byte + 4].try_into().unwrap());
        assert!(left.abs_diff(707) <= 2 && right.abs_diff(354) <= 2, "left={left}, right={right}");
        let inherited_byte = ((1.1 * f64::from(MIX_RATE)) as usize) * 4;
        let inherited_left = i16::from_le_bytes(inherited_volume.stdout[inherited_byte..inherited_byte + 2].try_into().unwrap());
        assert!(inherited_left.abs_diff(354) <= 2, "ancestor volume did not reach nested audio: {inherited_left}");
        let original_seek = i16::from_le_bytes(seek.stdout[0..2].try_into().unwrap());
        let inherited_seek = i16::from_le_bytes(inherited_fade_seek.stdout[0..2].try_into().unwrap());
        assert!(i32::from(inherited_seek).abs_diff((f32::from(original_seek) * 0.375).round() as i32) <= 3,
            "ancestor fade must use the leaf's absolute seek position: {original_seek} -> {inherited_seek}");
        let sample_at = |time: f64| {
            let byte = (time * f64::from(MIX_RATE) * 4.0) as usize;
            (
                i16::from_le_bytes(output.stdout[byte..byte + 2].try_into().unwrap()),
                i16::from_le_bytes(output.stdout[byte + 2..byte + 4].try_into().unwrap()),
            )
        };
        assert_eq!(sample_at(0.5), (0, 0)); // Gap before the scene clip.
        // FFmpeg builds round gains by one LSB differently (x86-64 vs Apple silicon).
        let near = |time, (l, r): (i16, i16)| {
            let (left, right) = sample_at(time);
            assert!(left.abs_diff(l) <= 1 && right.abs_diff(r) <= 1, "{time}s: left={left}, right={right}");
        };
        near(1.1, (707, 354)); // Parent sound and both track gains multiply.
        near(2.9, (354, 177)); // The parent clip stops at 3 s.
        assert_eq!(output.stdout.len(), (3 * MIX_RATE * 4) as usize);
        assert!(seek.status.success(), "{}", String::from_utf8_lossy(&seek.stderr));
        assert_eq!(seek.stdout.len(), (MIX_RATE * 5 / 4 * 4) as usize);
        let sample = i16::from_le_bytes(seek.stdout[19_200..19_202].try_into().unwrap());
        assert!(sample.abs_diff(354) <= 2);
        assert!(faded_seek.status.success(), "{}", String::from_utf8_lossy(&faded_seek.stderr));
        let faded = i16::from_le_bytes(faded_seek.stdout[1920..1922].try_into().unwrap());
        assert!(faded.abs_diff(85) <= 2, "both fades must retain their timeline positions after seek: {faded}");
    }

    #[test]
    fn visible_video_audio_is_mixed_but_muted_or_silent_video_is_not() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let source = std::env::temp_dir().join(format!("svvm-video-audio-{}-{nonce}.mp4", std::process::id()));
        let silent = std::env::temp_dir().join(format!("svvm-video-silent-{}-{nonce}.mp4", std::process::id()));
        for (path, audio) in [(&source, true), (&silent, false)] {
            let mut ffmpeg = Command::new("ffmpeg");
            ffmpeg.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=black:s=16x16:r=10:d=1"]);
            if audio {
                ffmpeg.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-shortest"]);
            }
            assert!(ffmpeg.arg(path).status().unwrap().success());
        }
        let clip = Clip { portrait: None, source: Some(source.to_string_lossy().into_owned()),
        ..crate::document::clip(1, "Video", 0, 10, ClipKind::Video) };
        let mut project = Project::sample();
        project.frame_rate_num = 10;
        project.frame_rate_den = 1;
        project.tracks = vec![Track {
            id: 1, name: "Video".into(), kind: TrackKind::Video, visible: true, muted: false,
            volume: 100.0, color_argb: crate::document::DEFAULT_TRACK_COLOR, audio: Default::default(), clips: vec![clip.clone()],
        }];
        let mixed = mix_command(&project, 0, 0).unwrap().unwrap().args(["-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(mixed.status.success(), "{}", String::from_utf8_lossy(&mixed.stderr));
        assert!(mixed.stdout.iter().any(|&sample| sample != 0));

        project.tracks[0].clips[0].effects = vec![ClipEffect::Invert, ClipEffect::Volume { percent: 0.0 }];
        let muted_effect = mix_command(&project, 0, 0).unwrap().unwrap()
            .args(["-f", "s16le", "pipe:1"]).output().unwrap();
        assert!(muted_effect.status.success() && muted_effect.stdout.len() == mixed.stdout.len());
        assert!(muted_effect.stdout.iter().all(|&byte| byte == 0));

        project.tracks[0].muted = true;
        assert!(mix_command(&project, 0, 0).unwrap().is_none());
        project.tracks[0].muted = false;
        project.tracks[0].clips[0].source = Some(silent.to_string_lossy().into_owned());
        assert!(mix_command(&project, 0, 0).unwrap().is_none());
        let _ = fs::remove_file(source);
        let _ = fs::remove_file(silent);
    }
}
