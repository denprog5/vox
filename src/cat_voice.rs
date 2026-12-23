//! Голос собирается на этом ПК только для текущего оповещения. До показа
//! в очереди лежит короткая реплика, без аудио и без фонового синтезатора.
mod sound;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::Instant;
use windows::Media::SpeechSynthesis::{
    SpeechAppendedSilence, SpeechPunctuationSilence, SpeechSynthesizer, VoiceGender,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::HSTRING;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

pub const SAMPLE: &str = "Лис, спасибо за 250 рублей! На рыбку для кота. Удачного стрима!";
const NO_VOICE: &str = "Добавьте русский голос в параметрах речи Windows и повторите проверку.";
const FAILED: &str = "Windows не смогла озвучить донат. Проверьте голос в настройках Vox.";

struct Line {
    ticket: String,
    created: Instant,
    intro: String,
    message: String,
    donation_id: Option<String>,
}

#[derive(Default)]
pub struct Queue(VecDeque<Line>);

impl Queue {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn hide_messages(&mut self) {
        for line in &mut self.0 {
            line.message.clear();
            line.donation_id = None;
        }
    }

    pub fn push(&mut self, event: &Value) -> Option<String> {
        let mut bytes = [0; 16];
        // Случайная одноразовая ссылка. В адресе нет ни имени, ни текста.
        if unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                16,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } != 0
        {
            return None;
        }
        let ticket = u128::from_le_bytes(bytes).to_string();
        let name = clean(event["name"].as_str().unwrap_or(""), 32);
        let name = if name.is_empty() {
            "Аноним"
        } else {
            &name
        };
        let amount = amount(event["amount"].as_str().unwrap_or(""));
        // Не меньше очереди доната в оверлее, иначе без голоса останется ближайший показ.
        if self.0.len() >= 64 {
            self.0.pop_front();
        }
        self.0.push_back(Line {
            created: Instant::now(),
            ticket: ticket.clone(),
            intro: format!("{name}, спасибо за {amount}!"),
            donation_id: event["donationId"].as_str().map(str::to_owned),
            message: clean(event["message"].as_str().unwrap_or(""), 240),
        });
        Some(ticket)
    }

    pub fn take(&mut self, ticket: &str) -> Option<(String, Option<String>)> {
        let i = self.0.iter().position(|v| v.ticket == ticket)?;
        let line = self.0.remove(i)?;
        if line.created.elapsed().as_secs() > 900 {
            return None;
        }
        Some((
            if line.message.is_empty() {
                line.intro
            } else {
                format!("{} {}", line.intro, line.message)
            },
            line.donation_id,
        ))
    }
}

fn clean(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut left = limit;
    for word in text.split_whitespace() {
        let word = if word.contains("://") || word.starts_with("www.") {
            "ссылка"
        } else {
            word
        };
        let word: String = word
            .chars()
            .filter(|c| c.is_alphanumeric() || ".,!?-:«»".contains(*c))
            .take(40)
            .collect();
        if word.is_empty() {
            continue;
        }
        let len = word.chars().count();
        if len > left {
            break;
        }
        left = left.saturating_sub(len + 1);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    out
}

fn amount(value: &str) -> String {
    let Some((number, currency)) = value.split_once(' ') else {
        return clean(value, 24);
    };
    let names = match currency {
        "RUB" | "₽" => ["рубль", "рубля", "рублей"],
        "USD" => ["доллар", "доллара", "долларов"],
        "EUR" => ["евро"; 3],
        "KZT" => ["тенге"; 3],
        _ => return clean(value, 24),
    };
    let number = number.trim_end_matches(".00");
    if let Ok(n) = number.parse::<u64>() {
        let form = match (n % 100, n % 10) {
            (11..=14, _) => 2,
            (_, 1) => 0,
            (_, 2..=4) => 1,
            _ => 2,
        };
        format!("{n} {}", names[form])
    } else {
        format!("{} {}", clean(number, 16).replace('.', ","), names[1])
    }
}

// WinRT и голос живут на одном потоке с низким приоритетом. При серии
// донатов используем тот же движок, после 15 с простоя освобождаем его.
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

type Audio = Result<Vec<u8>, &'static str>;
type Job = (String, u8, std::sync::mpsc::Sender<Audio>);

pub fn render(text: &str, pitch: u8, deadline: Instant) -> Audio {
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;
    // Канал без буфера. Если рабочий поток уже завершил ожидание, try_send
    // вернёт исходное задание, и его примет следующий поток.
    static WORKER: Mutex<Option<mpsc::SyncSender<Job>>> = Mutex::new(None);
    let (reply, result) = mpsc::channel();
    let mut job = (text.to_owned(), pitch, reply);
    let wait = |result: mpsc::Receiver<Audio>| {
        result
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(Err(FAILED))
    };
    let mut worker = WORKER.lock().unwrap();
    while let Some(tx) = worker.as_ref() {
        match tx.try_send(job) {
            Ok(()) => {
                drop(worker);
                return wait(result);
            }
            Err(mpsc::TrySendError::Disconnected(line)) => {
                job = line;
                break;
            }
            // Готовится другая реплика. Ждём свою очередь, а не молчим.
            Err(mpsc::TrySendError::Full(line)) => {
                if Instant::now() >= deadline {
                    return Err("Голос занят. Повторите через секунду.");
                }
                job = line;
                drop(worker);
                std::thread::sleep(Duration::from_millis(50));
                worker = WORKER.lock().unwrap();
            }
        }
    }
    let (tx, rx) = mpsc::sync_channel(0);
    std::thread::Builder::new()
        .name("cat-voice".into())
        .spawn(move || {
            crate::win::lower_current_thread();
            if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                let _ = job.2.send(Err(FAILED));
                return;
            }
            let _apartment = Apartment;
            let Ok((synth, base)) = russian_voice() else {
                let _ = job.2.send(Err(NO_VOICE));
                return;
            };
            loop {
                let audio = synthesize(&synth, base, &job.0, job.1);
                let failed = audio.is_err();
                let _ = job.2.send(audio);
                drop(job);
                if failed {
                    break;
                }
                match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(next) => job = next,
                    Err(_) => break,
                }
            }
        })
        .map_err(|_| FAILED)?;
    *worker = Some(tx);
    drop(worker);
    wait(result)
}

fn russian_voice() -> Result<(SpeechSynthesizer, f64), &'static str> {
    let synth = SpeechSynthesizer::new().map_err(|_| NO_VOICE)?;
    let voices = SpeechSynthesizer::AllVoices().map_err(|_| NO_VOICE)?;
    let mut selected = None;
    for voice in voices {
        if voice
            .Language()
            .is_ok_and(|lang| lang.to_string().starts_with("ru-"))
        {
            let female = voice.Gender().ok() == Some(VoiceGender::Female);
            selected = Some(voice);
            if female {
                break;
            }
        }
    }
    let voice = selected.ok_or(NO_VOICE)?;
    synth.SetVoice(&voice).map_err(|_| NO_VOICE)?;
    let base = if voice.Gender().ok() == Some(VoiceGender::Male) {
        1.25
    } else {
        1.04
    };
    Ok((synth, base))
}
fn synthesize(synth: &SpeechSynthesizer, base: f64, text: &str, pitch: u8) -> Audio {
    let tone = f64::from(pitch.min(100)) / 100.0;
    let options = synth.Options().map_err(|_| FAILED)?;
    options
        .SetAudioPitch(base + tone * 0.43)
        .map_err(|_| FAILED)?;
    options.SetSpeakingRate(1.02).map_err(|_| FAILED)?;
    let _ = options.SetAppendedSilence(SpeechAppendedSilence::Min);
    let _ = options.SetPunctuationSilence(SpeechPunctuationSilence::Min);
    // Только обычный текст, зритель не может передать инструкции SSML.
    let stream = synth
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))
        .and_then(|op| op.join())
        .map_err(|_| FAILED)?;
    let size = stream.Size().map_err(|_| FAILED)?;
    if !(44..=8_000_000).contains(&size) {
        return Err(FAILED);
    }
    let input = stream.GetInputStreamAt(0).map_err(|_| FAILED)?;
    let reader = DataReader::CreateDataReader(&input).map_err(|_| FAILED)?;
    let n = reader
        .LoadAsync(size as u32)
        .and_then(|op| op.join())
        .map_err(|_| FAILED)?;
    if u64::from(n) != size {
        return Err(FAILED);
    }
    let mut data = vec![0; n as usize];
    reader.ReadBytes(&mut data).map_err(|_| FAILED)?;
    sound::cat(&data, tone as f32).ok_or(FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Требуется установленный русский голос Windows, без воспроизведения звука"]
    fn russian_voice_sample() {
        let start = Instant::now();
        let data = render(SAMPLE, 50, start + std::time::Duration::from_secs(10)).unwrap();
        println!("{} bytes, cold {:?}", data.len(), start.elapsed());
        assert_eq!(&data[0..4], b"RIFF");
        assert!(data.len() > 60_000);
        if let Some(path) = std::env::var_os("VOX_SAMPLE_PATH") {
            std::fs::write(path, data).unwrap();
        }
    }

    #[test]
    fn one_play_per_ticket_and_private_text_can_be_revoked() {
        let mut q = Queue::default();
        let event = serde_json::json!({"name":"Лис","amount":"251 RUB","message":"Секрет"});
        let id = q.push(&event).unwrap();
        assert_eq!(q.take(&id).unwrap().0, "Лис, спасибо за 251 рубль! Секрет");
        assert!(q.take(&id).is_none());
        let id = q.push(&event).unwrap();
        q.hide_messages();
        assert!(!q.take(&id).unwrap().0.contains("Секрет"));
        let id = q.push(&event).unwrap();
        q.clear();
        assert!(q.take(&id).is_none());
        assert_eq!(amount("13 RUB"), "13 рублей");
        assert_eq!(amount("23.00 RUB"), "23 рубля");
        assert_eq!(clean("Привет! https://example.com", 45), "Привет! ссылка");
    }
}
