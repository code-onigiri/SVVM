use std::{process::Command, sync::LazyLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Encoder {
    #[default]
    Cpu,
    Nvenc,
    Vaapi,
    QuickSync,
    VideoToolbox,
}

impl Encoder {
    pub(crate) const HARDWARE: [Self; 4] = [Self::Nvenc, Self::Vaapi, Self::QuickSync, Self::VideoToolbox];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU (libx264)",
            Self::Nvenc => "NVIDIA NVENC",
            Self::Vaapi => "VAAPI",
            Self::QuickSync => "Intel Quick Sync",
            Self::VideoToolbox => "Apple VideoToolbox",
        }
    }

    pub(crate) fn codec(self) -> Option<&'static str> {
        match self {
            Self::Cpu => Some("libx264"),
            Self::Nvenc => Some("h264_nvenc"),
            Self::Vaapi => Some("h264_vaapi"),
            Self::QuickSync => Some("h264_qsv"),
            Self::VideoToolbox => Some("h264_videotoolbox"),
        }
    }
}

thread_local! { static ACTIVE: std::cell::Cell<Encoder> = const { std::cell::Cell::new(Encoder::Cpu) }; }
static AVAILABLE: LazyLock<Vec<Encoder>> = LazyLock::new(|| {
    let Ok(output) = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
    else {
        return vec![Encoder::Cpu];
    };
    let text = String::from_utf8_lossy(&output.stdout);
    if cfg!(target_os = "macos") {
        return available_from(&text, false, false, false, true);
    }
    let nvenc_device = std::path::Path::new("/dev/nvidia0").exists();
    let vaapi_device = std::path::Path::new("/dev/dri/renderD128").exists();
    let qsv_device = std::fs::read_dir("/dev/dri").ok().is_some_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
    });
    available_from(&text, nvenc_device, vaapi_device, qsv_device, false)
});

/// Only the export worker and its explicitly scoped encoder thread inherit the choice.
pub(crate) fn with_encoder<T>(encoder: Encoder, f: impl FnOnce() -> T) -> T {
    ACTIVE.with(|active| {
        let previous = active.replace(encoder);
        struct Restore<'a>(&'a std::cell::Cell<Encoder>, Encoder);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(active, previous);
        f()
    })
}

pub(crate) fn selected() -> Encoder {
    ACTIVE.get()
}

pub(crate) fn available() -> &'static [Encoder] {
    &AVAILABLE
}

fn available_from(
    output: &str,
    nvenc_device: bool,
    vaapi_device: bool,
    qsv_device: bool,
    macos: bool,
) -> Vec<Encoder> {
    let mut result = vec![Encoder::Cpu];
    for encoder in Encoder::HARDWARE {
        let present = output.lines().any(|line| {
            line.split_whitespace()
                .any(|word| word == encoder.codec().unwrap())
        });
        let device_present = match encoder {
            Encoder::Nvenc => nvenc_device,
            Encoder::Vaapi => vaapi_device,
            Encoder::QuickSync => qsv_device,
            Encoder::VideoToolbox => macos,
            Encoder::Cpu => true,
        };
        if present && device_present {
            result.push(encoder);
        }
    }
    result
}

pub(crate) fn check_available(encoder: Encoder) -> Result<(), String> {
    if encoder == Encoder::Cpu {
        return Ok(());
    }
    check_available_from(encoder, available())
}

fn check_available_from(encoder: Encoder, available: &[Encoder]) -> Result<(), String> {
    if available.contains(&encoder) {
        return Ok(());
    }
    let hint = match encoder {
        Encoder::Nvenc => {
            "Install an FFmpeg build with h264_nvenc and check the NVIDIA driver/device."
        }
        Encoder::Vaapi => {
            "Install an FFmpeg build with h264_vaapi and check /dev/dri/renderD* permissions."
        }
        Encoder::QuickSync => {
            "Install an FFmpeg build with h264_qsv and check the Intel /dev/dri/renderD* device."
        }
        Encoder::VideoToolbox => "Apple VideoToolbox requires macOS and FFmpeg with h264_videotoolbox.",
        Encoder::Cpu => return Ok(()),
    };
    Err(format!("{} is unavailable. {hint}", encoder.label()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_list_always_keeps_cpu_and_hardware_is_selectable() {
        assert_eq!(available_from("", false, false, false, true), vec![Encoder::Cpu]);
        let apple = " V....D h264_videotoolbox VideoToolbox H.264 Encoder";
        assert_eq!(available_from(apple, false, false, false, true), [Encoder::Cpu, Encoder::VideoToolbox]);
        assert_eq!(available_from(apple, false, false, false, false), [Encoder::Cpu]);
        assert!(
            Encoder::HARDWARE
                .iter()
                .all(|encoder| encoder.codec().is_some())
        );
    }
    #[test]
    fn availability_requires_both_ffmpeg_encoder_and_device() {
        let output = r#" V....D h264_nvenc NVIDIA H.264 encoder
 V....D h264_vaapi H.264/AVC (VAAPI) encoder
 V....D h264_qsv H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (Intel Quick Sync Video acceleration) (codec h264)"#;
        assert_eq!(
            available_from(output, false, true, true, false),
            vec![Encoder::Cpu, Encoder::Vaapi, Encoder::QuickSync]
        );
        assert_eq!(
            available_from(
                " V....D h264_nvenc NVIDIA H.264 encoder",
                true,
                false,
                false,
                false
            ),
            vec![Encoder::Cpu, Encoder::Nvenc]
        );
    }

    #[test]
    fn unavailable_encoder_reports_driver_or_device_guidance() {
        let error = check_available_from(Encoder::Nvenc, &[Encoder::Cpu]).unwrap_err();
        assert!(error.contains("NVIDIA NVENC"));
        assert!(error.contains("h264_nvenc"));
    }

    #[test]
    fn selected_encoder_is_scoped_and_restored() {
        let before = selected();
        with_encoder(Encoder::QuickSync, || {
            assert_eq!(selected(), Encoder::QuickSync);
            assert_eq!(std::thread::spawn(selected).join().unwrap(), Encoder::Cpu);
        });
        assert_eq!(selected(), before);
    }
}
