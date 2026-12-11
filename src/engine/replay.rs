//! VOX_REPLAY — каталог WAV для проверки, VOX_REPLAY_TRAIN (необязательно)
//! — отдельный каталог с подпапками neutral, laugh и т. д. для одного диктора.
//! cargo test --release replay_wav -- --ignored --nocapture
//! Время событий в звуке, без задержки декодирования слов и OBS.
use super::*;

fn read(path: &std::path::Path) -> Vec<f32> {
    let (pcm, rate) = voice::read_wav(path).unwrap();
    if rate == 16000 {
        pcm
    } else {
        LinearResampler::create(rate as i32, 16000)
            .unwrap()
            .resample(&pcm, true)
    }
}

#[test]
#[ignore = "requires a directory of WAV files and bundled models"]
fn replay_wav() {
    let dir = PathBuf::from(std::env::var_os("VOX_REPLAY").expect("VOX_REPLAY"));
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "wav"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let mut tagger = Tagger::load(&PathBuf::from("models").join(SOUND_MODEL)).unwrap();
    let mut takes = Vec::new();
    if let Some(training) = std::env::var_os("VOX_REPLAY_TRAIN") {
        for (c, name) in voice::CLASSES.iter().enumerate() {
            let folder = PathBuf::from(&training).join(name);
            if !folder.exists() {
                continue;
            }
            let mut paths: Vec<_> = folder.read_dir().unwrap().map(|f| f.unwrap().path()).collect();
            paths.sort();
            for path in paths {
                if path.extension().is_none_or(|s| s != "wav") {
                    continue;
                }
                let mut pcm = read(&path);
                pcm.truncate((train_seconds(name) * 16000.0) as usize);
                let (feats, aug, _) = voice::take_features(&tagger, &pcm);
                if !feats.is_empty() {
                    takes.push((c, feats, aug));
                }
            }
        }
        assert!(!takes.is_empty());
    }
    let (mut model, report) = voice::build(&takes);
    if !takes.is_empty() {
        eprintln!(
            "validation {:?}, active {:?}",
            report.acc,
            model.as_ref().map(|m| &m.classes)
        );
    }
    let mut asr = Asr::spawn(PathBuf::from("models").join(WORDS_MODEL), thread::current());
    assert!(matches!(asr.rx.recv().unwrap(), AsrMsg::Ready(Ok(()))));
    for path in files {
        let mut pcm = read(&path);
        let duration = pcm.len() / 16;
        pcm.resize(pcm.len() + 16000, 0.0);
        let mut w = Worker::new(Config::default(), SharedHub::default());
        w.model = model.take();
        w.report = report.clone();
        w.asr = Some(asr);
        w.asr_state = AsrState::Ready;
        w.tagger = Some(tagger);
        let start = Instant::now();
        let mut tags = 0;
        let mut events = Vec::new();
        let mut prev = String::new();
        let mut peak = [0.0f32; 4];
        let mut asr_ms = 0.0;
        for (i, frame) in pcm.chunks_exact(160).enumerate() {
            let ms = (i + 1) as u64 * 10;
            let now = start + Duration::from_millis(ms);
            let last = w.last_tag;
            w.on_frame(frame, now, true);
            if w.last_tag != last {
                tags += 1;
                for (j, e) in EMOTIONS.iter().enumerate() {
                    peak[j] = peak[j].max(w.levels[e]);
                }
            }
            while !w.pending.is_empty() {
                let AsrMsg::Text { id, text, ms } = w.asr.as_ref().unwrap().rx.recv().unwrap() else {
                    panic!("missing ASR result")
                };
                asr_ms += ms;
                w.on_words(id, text, ms, now);
            }
            let mut e = w.emotion_now(now);
            if e == "none" && w.voice == Voice::Shout {
                e = "shout".into();
            }
            if e != prev && e != "none" {
                events.push(json!([ms, e]));
            }
            prev = e;
        }
        println!(
            "{}",
            json!({"file":path.file_name().unwrap().to_string_lossy(),
            "audio_ms":duration, "tags":tags, "events":events, "peak":peak,
            "elapsed_ms":start.elapsed().as_millis(), "asr_ms":asr_ms})
        );
        tagger = w.tagger.take().unwrap();
        model = w.model.take();
        asr = w.asr.take().unwrap();
    }
}
