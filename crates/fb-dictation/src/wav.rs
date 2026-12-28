//! Sound as numbers: the WAV the engine reads, and another rate.

/// The rate everything here has: what the engine wants.
pub const RATE: u32 = 16_000;

/// A mono 16-bit WAV of `samples`.
pub fn encode(samples: &[f32]) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX - 36);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// The samples of a WAV made by [`encode`] or like it (mono, 16 bits, [`RATE`]): a test's microphone.
pub fn decode(wav: &[u8]) -> Option<Vec<f32>> {
    let at = wav.windows(4).position(|w| w == b"data")? + 8;
    let right = wav.get(22..24)? == [1, 0]
        && wav.get(24..28)? == RATE.to_le_bytes()
        && wav.get(34..36)? == [16, 0];
    right.then(|| {
        wav[at..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
            .collect()
    })
}

/// Another rate down to [`RATE`], one packet after the other: each sample is the mean of those it stands for, and what a
/// packet leaves over goes with the next.
pub struct Down {
    step: f64,
    /// How much of the sample now made is still to come, and its sum so far.
    left: f64,
    sum: f64,
}

impl Down {
    pub fn from(rate: u32) -> Self {
        let step = f64::from(rate.max(1)) / f64::from(RATE);
        Self {
            step,
            left: step,
            sum: 0.0,
        }
    }

    pub fn take(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        for s in input {
            let mut part = 1.0;
            while part >= self.left {
                self.sum += f64::from(*s) * self.left;
                part -= self.left;
                out.push((self.sum / self.step) as f32);
                (self.sum, self.left) = (0.0, self.step);
            }
            self.sum += f64::from(*s) * part;
            self.left -= part;
        }
        out
    }
}

/// How loud `samples` are: 0 is silence, 1 the most there is.
pub fn loud(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_comes_back() {
        let s = [0.0, 0.5, -0.5, 1.0];
        let back = decode(&encode(&s)).unwrap();
        assert!(s.iter().zip(&back).all(|(a, b)| (a - b).abs() < 0.001));
        assert!(decode(b"no wav").is_none());
    }

    #[test]
    fn packets_of_any_size_give_the_right_length() {
        for rate in [48_000, 44_100, 96_000, 16_000, 8_000] {
            let mut d = Down::from(rate);
            let one = vec![0.25; rate as usize];
            let all: Vec<f32> = one.chunks(441).flat_map(|c| d.take(c)).collect();
            assert!(
                all.len().abs_diff(RATE as usize) <= 1,
                "{rate}: {}",
                all.len()
            );
            assert!(all.iter().all(|s| (s - 0.25).abs() < 0.001));
        }
    }
}
