//! Обработка моно PCM за один проход. На выходе обычный WAV для источника OBS.
use std::f32::consts::TAU;

fn pcm(wav: &[u8]) -> Option<(usize, &[u8])> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut pos = 12;
    let mut rate = None;
    while let Some(header) = wav.get(pos..pos + 8) {
        let n = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        pos += 8;
        let chunk = wav.get(pos..pos + n)?;
        match &header[..4] {
            b"fmt " => {
                if chunk.get(..4)? != [1, 0, 1, 0] || chunk.get(14..16)? != [16, 0] {
                    return None;
                }
                let hz = u32::from_le_bytes(chunk[4..8].try_into().ok()?);
                if !(8000..=48000).contains(&hz) {
                    return None;
                }
                rate = Some(hz as usize);
            }
            b"data" if n >= 4 && n.is_multiple_of(2) => return Some((rate?, chunk)),
            _ => {}
        }
        pos += n + (n & 1);
    }
    None
}

fn write_sample(out: &mut Vec<u8>, sample: f32) {
    out.extend_from_slice(&(sample as i16).to_le_bytes());
}

// Короткое «мяу» с подъёмом и спадом основного тона. Два резонанса
// перемещаются от закрытого «м» через открытое «я» к округлому «у».
fn meow(out: &mut Vec<u8>, rate: usize, tone: f32) {
    let count = rate * 47 / 100;
    let mut phase = 0.0;
    for i in 0..count {
        let x = i as f32 / count as f32;
        let open = ((x - 0.09) * 5.5).clamp(0., 1.) * ((0.91 - x) * 2.1).clamp(0., 1.);
        let pitch = (310. + 270. * (x * 3.1).min(1.).sin() + 68. * open - 200. * x * x
            + 10. * (x * TAU * 3.7).sin())
            * (0.87 + tone * 0.26);
        phase += TAU * pitch / rate as f32;
        let a = 370. + 700. * open;
        let b = 2450. - 1450. * x * x;
        let mut y = 0.;
        let mut power = 0.;
        for harmonic in 1..=10 {
            let k = harmonic as f32;
            let f = k * pitch;
            if f > rate as f32 * 0.46 {
                break;
            }
            let amp = 0.40 / k
                + 0.9 / (1. + ((f - a) / 260.).powi(2))
                + 0.6 * open / (1. + ((f - b) / 330.).powi(2));
            y += amp * (k * phase).sin();
            power += amp * amp;
        }
        let env = (x * 8.).min(1.) * ((1. - x) * 2.9).min(1.) * (0.55 + 0.45 * open);
        write_sample(out, y / power.sqrt() * env * 5200.);
    }
    out.resize(out.len() + 2 * (rate / 22), 0);
}

pub(super) fn cat(wav: &[u8], tone: f32) -> Option<Vec<u8>> {
    let (rate, data) = pcm(wav)?;
    let len = data.len() / 2;
    let mut out = Vec::with_capacity(data.len() + rate * 2);
    out.resize(44, 0);
    meow(&mut out, rate, tone);
    let sample = |i: usize| i16::from_le_bytes([data[2 * i], data[2 * i + 1]]) as f32;
    let mut cursor = 0.0_f64;
    let mut index = 0;
    let mut quiet = 0;
    // Модуляцию пересчитываем раз в 32 отсчёта, а не для каждого сэмпла.
    while cursor < (len - 1) as f64 && index < rate * 28 {
        let t = index as f32 / rate as f32;
        let speed =
            1.075 + 0.13 * tone + 0.042 * (TAU * t * 2.35).sin() + 0.014 * (TAU * t * 7.4).sin();
        let purr = 0.94 + 0.06 * (TAU * t * 25.5).sin();
        for _ in 0..32 {
            let n = cursor as usize;
            if n + 1 >= len {
                break;
            }
            let s = sample(n);
            // У части русских голосов пауза после фразы длится почти секунду.
            // Сокращаем только тишину, не ускоряя произношение слов.
            if s.abs() < 60.0 {
                quiet += 1;
                if quiet > rate / 4 {
                    cursor += speed as f64;
                    continue;
                }
            } else {
                quiet = 0;
            }
            write_sample(
                &mut out,
                (s + (sample(n + 1) - s) * (cursor - n as f64) as f32) * purr,
            );
            cursor += speed as f64;
            index += 1;
        }
    }
    let fade = (index / 2).min(rate / 20);
    for i in 0..fade {
        let p = out.len() - 2 * (i + 1);
        let s = i16::from_le_bytes([out[p], out[p + 1]]) as i32;
        out[p..p + 2].copy_from_slice(&((s * i as i32 / fade as i32) as i16).to_le_bytes());
    }
    let size = out.len() as u32;
    out[..4].copy_from_slice(b"RIFF");
    out[4..8].copy_from_slice(&(size - 8).to_le_bytes());
    out[8..16].copy_from_slice(b"WAVEfmt ");
    out[16..24].copy_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
    out[24..28].copy_from_slice(&(rate as u32).to_le_bytes());
    out[28..32].copy_from_slice(&(2 * rate as u32).to_le_bytes());
    out[32..40].copy_from_slice(b"\x02\x00\x10\x00data");
    out[40..44].copy_from_slice(&(size - 44).to_le_bytes());
    Some(out)
}
