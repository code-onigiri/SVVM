use crate::meter_dsp::Analyzer;
use std::{io::{self, Read, Write}, sync::mpsc::{self, Receiver, Sender, TryRecvError}, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Levels {
    pub peak: [f32; 3],
    pub rms: [f32; 3],
    pub hold: [f32; 3],
}

impl Default for Levels {
    fn default() -> Self { Self { peak: [-60.; 3], rms: [-60.; 3], hold: [-60.; 3] } }
}

pub(crate) struct Meter {
    rx: Receiver<Levels>,
    start: Instant,
    speed: u16,
    next: u64,
    pub levels: Levels,
}

impl Meter {
    pub fn new(speed: u16) -> (Self, Sender<Levels>) {
        let (tx, rx) = mpsc::channel();
        (Self { rx, start: Instant::now(), speed, next: 0, levels: Levels::default() }, tx)
    }

    pub fn update(&mut self) -> bool { self.advance(self.start.elapsed()) }

    fn advance(&mut self, elapsed: Duration) -> bool {
        let tick = (elapsed.as_secs_f64() * 60. * f64::from(self.speed) / 100.) as u64;
        let old = self.levels;
        while self.next <= tick {
            match self.rx.try_recv() {
                Ok(levels) => { self.levels = levels; self.next += 1; }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => { self.levels = Levels::default(); break; }
            }
        }
        old != self.levels
    }
}

// FFplay buffers ahead. Forward the original PCM without padding the audible tail.
pub(crate) fn forward(mut input: impl Read, mut player: impl Write, tx: Sender<Levels>) -> io::Result<()> {
    let mut analyzer = Analyzer::default();
    let mut block = [0; 6400];
    loop {
        let mut used = 0;
        while used < block.len() {
            match input.read(&mut block[used..]) {
                Ok(0) => break,
                Ok(n) => used += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        if used == 0 { return Ok(()); }
        player.write_all(&block[..used])?;
        block[used..].fill(0);
        if tx.send(analyzer.process(&block)).is_err() || used < block.len() { return Ok(()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffered_audio_tracks_speed_and_short_tail_without_extending_playback() {
        let (mut meter, tx) = Meter::new(200);
        let mut input = vec![0u8; 6400];
        input.extend_from_slice(&1f32.to_le_bytes());
        input.extend_from_slice(&0f32.to_le_bytes());
        let mut output = vec![];
        forward(input.as_slice(), &mut output, tx).unwrap();
        assert_eq!(output, input);
        meter.advance(Duration::from_millis(8));
        assert_eq!(meter.levels.peak[0], -60.);
        meter.advance(Duration::from_millis(9));
        assert_eq!(&meter.levels.peak[..2], &[0., -60.]);
        meter.advance(Duration::from_millis(17));
        assert_eq!(meter.levels, Levels::default());
    }
}
