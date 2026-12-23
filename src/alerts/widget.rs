//! Дополнительный поток DA по ссылке виджета «Оповещения». Он приносит озвучку и служит
//! вторым источником донатов: работает, даже если вход или API DonationAlerts недоступны.
//! Номер доната в обоих источниках один и тот же, поэтому в эфир он выходит один раз.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Read;
use std::sync::Condvar;
use tungstenite::Message;
use url::Url;

const WAIT: Duration = Duration::from_millis(2800);
const MAX_AUDIO: u64 = 6 * 1024 * 1024;
/// Владелец ссылки, которую подключили без входа в DonationAlerts.
const GUEST: [u8; 32] = [0; 32];
const WAITING: &str = "Канал открыт. Жду оповещение DA для проверки ссылки.";

#[derive(Serialize, Deserialize)]
struct Link {
    owner: [u8; 32],
    token: String,
    standard: Option<String>,
    /// Аккаунт DA. По нему ссылка переживает повторный вход, когда меняется ключ OAuth.
    #[serde(default)]
    account: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Bridge {
    state: Mutex<State>,
    ready: Condvar,
}

#[derive(Default)]
struct State {
    generation: u64,
    owner: Option<[u8; 32]>,
    link: Option<Link>,
    online: bool,
    note: String,
    clips: VecDeque<Clip>,
    account: Option<u64>,
    journal: Option<Journal>,
}

struct Packet {
    clip: Option<Clip>,
    event: Option<(String, Value)>,
    /// DA уже показывал это оповещение — вероятно, его повторили из кабинета.
    repeated: bool,
    note: &'static str,
}

struct Clip {
    id: String,
    url: Option<String>,
    voice: Option<String>,
}

fn path() -> std::path::PathBuf {
    config::app_dir().join("da-voice.dpapi")
}

fn token(input: &str) -> Option<String> {
    let url = Url::parse(input.trim()).ok()?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(
            url.host_str()?,
            "www.donationalerts.com"
                | "donationalerts.com"
                | "www.donationalerts.ru"
                | "donationalerts.ru"
        )
        || url.path().trim_end_matches('/') != "/widget/alerts"
    {
        return None;
    }
    let (_, value) = url.query_pairs().find(|(k, _)| k == "token")?;
    ((8..=512).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
    .then(|| value.into_owned())
}

fn audio_url(value: &str) -> Option<String> {
    if value.len() > 2048 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str()?,
            "files.donationalerts.com" | "files.donationalerts.ru"
        )
        && url.path().starts_with("/da/speechsynthesis/"))
    .then(|| url.to_string())
}

fn stored() -> Option<Link> {
    let bytes = protect(&std::fs::read(path()).ok()?, false)?;
    serde_json::from_slice(&bytes).ok()
}

fn save(link: &Link) -> Option<()> {
    let bytes = protect(&serde_json::to_vec(link).ok()?, true)?;
    counter::write_atomic(&path(), &bytes).ok()
}

impl State {
    fn publish(&self, hub: &SharedHub) {
        let standard = self.link.as_ref().and_then(|l| l.standard.as_ref());
        let clips: Vec<_> = self.clips.iter().filter(|c|c.url.is_some()).map(|c| {
            json!({"id":c.id,"known":c.voice.is_some(),"standard":standard.is_some() && c.voice.as_ref()==standard})
        }).collect();
        hub.sticky(
            "widgetVoice",
            json!({"t":"widgetVoice","linked":self.link.is_some(),"loggedIn":self.owner.is_some(),
            "online":self.online,"note":self.note,"standard":standard.is_some(),"clips":clips})
            .to_string(),
        );
        if self.owner == Some(GUEST) && self.link.is_some() {
            let text = if self.online {
                "Принимаю донаты по ссылке оповещений. Войдите, чтобы видеть историю."
            } else {
                "Подключаюсь по ссылке оповещений…"
            };
            Provider::Da.status(hub, text, false, false);
        }
    }
}

impl Bridge {
    /// `oauth` — ключ входа. Без него ссылка работает сама по себе.
    pub(super) fn begin(&self, hub: &SharedHub, oauth: Option<&str>, journal: Journal) {
        let owner = oauth.map_or(GUEST, |key| Sha256::digest(key.as_bytes()).into());
        let link = stored().filter(|l| owner == GUEST || l.owner == owner || l.owner == GUEST);
        let mut state = self.state.lock().unwrap();
        state.owner = Some(owner);
        state.journal = Some(journal);
        if let Some(link) = link {
            self.connect(&mut state, hub, link);
        } else {
            state.publish(hub);
        }
    }

    pub(super) fn online(&self) -> bool {
        self.state.lock().unwrap().online
    }

    /// Вход подтверждён. Ссылку этого же аккаунта возвращаем после повторного входа.
    pub(super) fn account(&self, hub: &SharedHub, account: u64) {
        let mut s = self.state.lock().unwrap();
        let Some(owner) = s.owner else { return };
        s.account = Some(account);
        if let Some(link) = s.link.as_mut() {
            if link.account != Some(account) || link.owner != owner {
                link.owner = owner;
                link.account = Some(account);
                let _ = save(link);
            }
        } else if let Some(mut link) = stored().filter(|l| l.account == Some(account)) {
            link.owner = owner;
            let _ = save(&link);
            self.connect(&mut s, hub, link);
        }
    }

    pub(super) fn close(&self, hub: &SharedHub, logout: bool) {
        let mut s = self.state.lock().unwrap();
        *s = State {
            generation: s.generation + 1,
            ..State::default()
        };
        if logout {
            remove_file(&mut s);
        }
        self.ready.notify_all();
        s.publish(hub);
    }

    fn connect(&self, s: &mut State, hub: &SharedHub, link: Link) {
        let generation = s.generation + 1;
        let secret = link.token.clone();
        *s = State {
            generation,
            owner: s.owner,
            link: Some(link),
            note: "Подключаю канал DA…".into(),
            account: s.account,
            journal: s.journal.take(),
            ..State::default()
        };
        self.ready.notify_all();
        s.publish(hub);
        let hub = hub.clone();
        thread::spawn(move || worker(hub, generation, secret));
    }

    pub(super) fn command(&self, hub: &SharedHub, cmd: &Value) {
        let mut s = self.state.lock().unwrap();
        if cmd["action"] == "unlinkVoice" {
            *s = State {
                generation: s.generation + 1,
                owner: s.owner,
                account: s.account,
                journal: s.journal.take(),
                ..State::default()
            };
            remove_file(&mut s);
            self.ready.notify_all();
            if s.owner == Some(GUEST) {
                Provider::Da.status(hub, "Не подключено", false, false);
            }
        } else if let Some(owner) = s.owner {
            if cmd["action"] == "linkVoice" {
                if let Some(token) = cmd["url"].as_str().and_then(token) {
                    let link = Link {
                        owner,
                        token,
                        standard: None,
                        account: s.account,
                    };
                    if save(&link).is_some() {
                        return self.connect(&mut s, hub, link);
                    }
                    s.note = "Не удалось сохранить ссылку с защитой Windows.".into();
                } else {
                    s.note = "Нужна полная ссылка виджета «Оповещения» DonationAlerts.".into();
                }
            } else {
                let key = if cmd["action"] == "resetStandard" {
                    None
                } else {
                    let Some(voice) = s
                        .clips
                        .iter()
                        .find(|c| cmd["id"] == c.id)
                        .and_then(|c| c.voice.clone())
                    else {
                        return;
                    };
                    Some(voice)
                };
                if let Some(link) = s.link.as_mut() {
                    let old = std::mem::replace(&mut link.standard, key);
                    if save(link).is_none() {
                        link.standard = old;
                        s.note = "Не удалось сохранить выбор.".into();
                    }
                }
            }
        } else {
            s.note = "Сначала войдите через DonationAlerts.".into();
        }
        s.publish(hub);
    }

    fn receive(&self, hub: &SharedHub, generation: u64, packet: Packet) {
        let mut s = self.state.lock().unwrap();
        if s.generation != generation {
            return;
        }
        s.note = packet.note.into();
        if let Some(clip) = packet.clip {
            // Неполный повтор не должен стирать уже полученный звук.
            if clip.url.is_none() && s.clips.iter().any(|c| c.id == clip.id && c.url.is_some()) {
                s.note = "Повтор пришёл без звука. Сохранил прежнюю дорожку.".into();
            } else {
                s.clips.retain(|c| c.id != clip.id);
                s.clips.push_front(clip);
                s.clips.truncate(240);
                self.ready.notify_all();
            }
        }
        s.publish(hub);
        // Дорожка уже на месте, поэтому показ сразу найдёт свой звук. Блокировку держим,
        // чтобы донат не попал в эфир после выхода из аккаунта.
        if let Some(journal) = &s.journal {
            let mut history = journal.lock().unwrap();
            match packet.event {
                Some((id, event)) => history.widget(id, event, packet.repeated, hub),
                None => history.refresh = true,
            }
        }
    }

    fn lookup(&self, id: &str) -> Option<(u64, String)> {
        let state = self.state.lock().unwrap();
        let generation = state.generation;
        let (s, _) = self
            .ready
            .wait_timeout_while(state, WAIT, |s| {
                s.online && s.generation == generation && !s.clips.iter().any(|c| c.id == id)
            })
            .unwrap();
        if generation != s.generation {
            return None;
        }
        let standard = s.link.as_ref()?.standard.as_ref();
        let clip = s.clips.iter().find(|c| c.id == id)?;
        if standard.is_some() && clip.voice.as_ref() == standard {
            return None;
        }
        Some((generation, clip.url.clone()?))
    }

    pub(crate) fn audio(&self, hub: &SharedHub, id: &str) -> Option<(&'static str, Vec<u8>)> {
        let (generation, url) = self.lookup(id)?;
        let result = download(&url);
        let mut s = self.state.lock().unwrap();
        if generation != s.generation {
            return None;
        }
        s.note = if result.is_some() {
            format!("№ {id} · дорожка DA загружена для воспроизведения.")
        } else {
            format!("№ {id} · не удалось получить дорожку DA. Включаю кота.")
        };
        s.publish(hub);
        result
    }
}

fn remove_file(s: &mut State) {
    if let Err(e) = std::fs::remove_file(path())
        && e.kind() != std::io::ErrorKind::NotFound
    {
        s.note = "Не удалось удалить сохранённую ссылку DA.".into();
    }
}

fn worker(hub: SharedHub, generation: u64, secret: String) {
    let bridge = &hub.da_voice;
    let mut pause = 3;
    loop {
        if bridge.state.lock().unwrap().generation != generation {
            return;
        }
        let start = Instant::now();
        let _ = listen(&hub, generation, &secret);
        let mut s = bridge.state.lock().unwrap();
        if s.generation != generation {
            return;
        }
        if s.online {
            log("da · ссылка оповещений отключилась");
        }
        s.online = false;
        s.note = "Нет связи с каналом оповещений DA. Переподключаюсь…".into();
        s.publish(&hub);
        bridge.ready.notify_all();
        if start.elapsed().as_secs() > 60 {
            pause = 3;
        }
        let _ = bridge
            .ready
            .wait_timeout_while(s, Duration::from_secs(pause), |s| {
                s.generation == generation
            })
            .unwrap();
        pause = (pause * 2).min(60);
    }
}

fn listen(hub: &SharedHub, generation: u64, secret: &str) -> Option<()> {
    let mut ws = live::socket(WIDGET_SOCKET).ok()?;
    let bridge = &hub.da_voice;
    let mut sent = false;
    let mut interval = Duration::from_secs(20);
    let mut ping = Instant::now();
    let mut last = ping;
    loop {
        if bridge.state.lock().unwrap().generation != generation {
            return None;
        }
        if (!sent && last.elapsed().as_secs() > 12)
            || last.elapsed() > interval * 2 + Duration::from_secs(10)
        {
            return None;
        }
        if ping.elapsed() >= interval {
            ws.send(Message::text("2")).ok()?;
            ping = Instant::now();
        }
        let Some(frame) = live::read(&mut ws).ok()? else {
            continue;
        };
        last = Instant::now();
        if let Some(data) = frame.strip_prefix('0') {
            let open: Value = serde_json::from_str(data).ok()?;
            interval = Duration::from_millis(open["pingInterval"].as_u64()?.clamp(3000, 60000));
        } else if frame == "40" && !sent {
            if bridge.state.lock().unwrap().generation != generation {
                return None;
            }
            let login = json!(["add-user",{"type":"alert_widget","token":secret}]);
            ws.send(Message::text(format!("42{login}"))).ok()?;
            sent = true;
            let mut s = bridge.state.lock().unwrap();
            if s.generation != generation {
                return None;
            }
            s.online = true;
            s.note = WAITING.into();
            s.publish(hub);
            log("da · ссылка оповещений на связи");
        } else if frame == "2" {
            ws.send(Message::text("3")).ok()?;
        } else if frame == "1" || frame == "41" || frame.starts_with("44") {
            return None;
        } else if sent && let Some(data) = frame.strip_prefix("42") {
            if let Some(packet) = parse(data) {
                bridge.receive(hub, generation, packet);
            }
        }
    }
}

fn parse(data: &str) -> Option<Packet> {
    let frame: Value = serde_json::from_str(data).ok()?;
    if frame[0] != "donation" {
        return None;
    }
    let mut d = match frame[1].as_str() {
        Some(raw) => serde_json::from_str::<Value>(raw).ok()?,
        None => frame[1].clone(),
    };
    let flag = |v: &Value| *v == true || *v == 1 || *v == "1";
    // В новом формате DA не указывает тип: донат узнаём по сумме и валюте.
    let typed = flag(&d["alert_type"]);
    if !typed && !d["alert_type"].is_null() {
        return None;
    }
    let mut packet = Packet {
        clip: None,
        event: None,
        repeated: flag(&d["is_shown"]),
        note: "Тест DA получен. Связь есть. У теста может не быть звука.",
    };
    if flag(&d["_is_test_alert"]) {
        return Some(packet);
    }
    if typed && let Some(fields) = d.as_object_mut() {
        fields.remove("name");
    }
    packet.event = live::donation(&d).filter(|(id, _)| id.parse::<u64>().is_ok_and(|n| n > 0));
    let Some((id, event)) = &packet.event else {
        packet.note = "DA прислал донат в незнакомом формате. Сверяю историю.";
        return typed.then_some(packet);
    };
    if event["recording"] == true {
        packet.note = "Получен донат с голосовой записью. Vox её не проигрывает.";
        return Some(packet);
    }
    let url = d["tts_url"].as_str().and_then(audio_url);
    packet.note = if url.is_some() {
        "DA прислал озвучку. Дорожка доступна для повтора в этом сеансе."
    } else if d["tts_url"].as_str().is_some_and(|s| !s.is_empty()) {
        "DA прислал неподдерживаемую ссылку. Использую голос кота."
    } else {
        "Оповещение получено без дорожки DA. Использую голос кота."
    };
    packet.clip = Some(Clip {
        id: id.clone(),
        url,
        voice: voice_key(&d),
    });
    Some(packet)
}

// ID голоса не входит в контракт DA. Не считаем файл, сумму или ник
// признаком оплаты. Сравнение возможно только при явном идентификаторе.
fn voice_key(d: &Value) -> Option<String> {
    let extra = &d["additional_data"];
    let parsed = extra
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    for object in [d, parsed.as_ref().unwrap_or(extra)] {
        for key in ["tts_voice_id", "voice_id"] {
            let id = match &object[key] {
                Value::Number(n) => n.to_string(),
                Value::String(s)
                    if (1..=64).contains(&s.len())
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) =>
                {
                    s.clone()
                }
                _ => continue,
            };
            return Some(format!("{key}:{id}"));
        }
    }
    None
}

fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Some("audio/wav")
    } else if bytes.starts_with(b"ID3") || matches!(bytes, [0xff,b,..] if b & 0xe0==0xe0) {
        Some("audio/mpeg")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else {
        None
    }
}

fn download(url: &str) -> Option<(&'static str, Vec<u8>)> {
    // Только CDN DA, без редиректов, cookie, OAuth и токена виджета.
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(4))
        .build();
    let response = agent.get(&audio_url(url)?).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut data = Vec::new();
    response
        .into_reader()
        .take(MAX_AUDIO + 1)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() < 44 || data.len() as u64 > MAX_AUDIO {
        return None;
    }
    Some((mime(&data)?, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Kind;
    const URL: &str = "https://files.donationalerts.com/da/speechsynthesis/123/test.wav";
    fn setup(hub: &SharedHub) {
        let mut s = hub.da_voice.state.lock().unwrap();
        s.link = Some(Link {
            token: "private-token".into(),
            owner: [1; 32],
            standard: None,
            account: None,
        });
    }
    fn receive(hub: &SharedHub, id: u64, attrs: Value) {
        let packet=json!(["donation",json!({"id":id,"alert_type":"1","message_type":"text","amount":"5.00","currency":"RUB","tts_url":URL,"additional_data":attrs.to_string()}).to_string()]);
        hub.da_voice
            .receive(hub, 0, parse(&packet.to_string()).unwrap());
    }

    #[test]
    fn link_without_login_reports_its_own_status() {
        let hub = SharedHub::default();
        setup(&hub);
        let mut s = hub.da_voice.state.lock().unwrap();
        s.owner = Some(GUEST);
        for (online, text) in [(false, "Подключаюсь"), (true, "Принимаю донаты")] {
            s.online = online;
            s.publish(&hub);
            let status = hub.last("da").unwrap();
            assert!(status["text"].as_str().unwrap().starts_with(text));
            assert_eq!(status["ok"], false);
        }
        assert_eq!(hub.last("widgetVoice").unwrap()["loggedIn"], true);
    }

    #[test]
    fn donation_reaches_the_overlay_through_the_link_alone() {
        let hub = SharedHub::default();
        setup(&hub);
        hub.sticky(
            "cfg",
            json!({"t":"cfg","cfg":{"donation_messages":true}}).to_string(),
        );
        let (_, rx) = hub.add(Kind::Avatar);
        rx.try_iter().count();
        let journal = Journal::default();
        hub.da_voice.state.lock().unwrap().journal = Some(journal.clone());
        // Прежний формат: строка JSON, тип "1", сумма с копейками.
        let old = json!({"id":"300","alert_type":"1","is_shown":"0","username":"Лис",
            "name":"Что угодно","amount":"100.00","currency":"RUB","message":"Давай!",
            "message_type":"text","date_created":"2026-12-17 20:47:00","tts_url":URL});
        // Новый формат: объект без alert_type.
        let new = json!({"id":301,"name":"Donations","is_shown":0,"username":"Кот","amount":5,
            "currency":"EUR","message":"","message_type":"text","payin_system":null});
        for (frame, sum) in [
            (json!(["donation", old.to_string()]), "100 RUB"),
            (json!(["donation", new]), "5 EUR"),
        ] {
            for _ in 0..2 {
                hub.da_voice
                    .receive(&hub, 0, parse(&frame.to_string()).unwrap());
            }
            let shown: Vec<_> = rx.try_iter().collect();
            assert_eq!(shown.len(), 1, "{shown:?}");
            let alert: Value = serde_json::from_str(&shown[0]).unwrap();
            assert_eq!(alert["amount"], sum);
        }
        assert_eq!(hub.da_voice.lookup("300").unwrap().1, URL);
        let first = &hub.last("donations").unwrap()["items"][1];
        assert_eq!(first["date"], "2026-12-17 20:47:00");
        assert_eq!(first["message"], "Давай!");
        // Незнакомый донат не теряем молча: сверяем историю через API.
        let odd = r#"["donation",{"alert_type":1,"id":302}]"#;
        hub.da_voice.receive(&hub, 0, parse(odd).unwrap());
        assert!(journal.lock().unwrap().refresh);
        // После выхода запоздавший донат в эфир не попадает.
        hub.da_voice.close(&hub, false);
        receive(&hub, 303, Value::Null);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn only_widget_links_and_da_speech_files() {
        assert_eq!(
            token("https://www.donationalerts.com/widget/alerts?token=sample123&group_id=1")
                .as_deref(),
            Some("sample123")
        );
        assert!(
            token("https://donationalerts.com.example.org/widget/alerts?token=sample123").is_none()
        );
        assert!(token("https://www.donationalerts.com/r/test?token=sample123").is_none());
        assert!(audio_url(URL).is_some());
        for bad in [
            "https://files.donationalerts.com@other.org/da/speechsynthesis/s.wav",
            "https://files.donationalerts.com/da/speechsynthesis/../not-speech",
            "http://files.donationalerts.com/da/speechsynthesis/test.wav",
            "https://other.invalid/s.wav",
        ] {
            assert!(audio_url(bad).is_none());
        }
        assert_eq!(mime(b"RIFF1234WAVE"), Some("audio/wav"));
        assert_eq!(mime(b"<!DOCTYPE html>"), None);
        let audio = parse(r#"["donation",{"alert_type":1,"id":2,"message_type":"audio","amount":1,"currency":"RUB"}]"#).unwrap();
        assert!(audio.clip.is_none());
        assert_eq!(audio.event.unwrap().1["recording"], true);
        let test = parse(r#"["donation",{"alert_type":1,"id":2,"_is_test_alert":true,"amount":1,"currency":"RUB"}]"#).unwrap();
        assert!(test.clip.is_none() && test.event.is_none());
        for other in [
            r#"["donation",{"alert_type":"4","id":2,"amount":1,"currency":"RUB"}]"#,
            r#"["donation",{"id":2,"username":"Кот"}]"#,
            r#"["donation",{"id":2,"name":"Follows","amount":1,"currency":"RUB"}]"#,
        ] {
            assert!(parse(other).is_none());
        }
    }

    #[test]
    fn clips_are_private_scoped_and_unknown_voices_prefer_da() {
        let hub = SharedHub::default();
        setup(&hub);
        let (_, rx) = hub.add(Kind::Avatar);
        receive(&hub, 100, json!({"randomness":10}));
        assert_eq!(hub.da_voice.lookup("100").unwrap().1, URL);
        assert!(hub.da_voice.lookup("101").is_none());
        // Синтетический необязательный ID, не гарантируется протоколом виджета.
        receive(&hub, 101, json!({"voice_id":"base"}));
        receive(&hub, 102, json!({"voice_id":"other"}));
        hub.da_voice
            .state
            .lock()
            .unwrap()
            .link
            .as_mut()
            .unwrap()
            .standard = Some("voice_id:base".into());
        assert!(hub.da_voice.lookup("101").is_none());
        assert!(hub.da_voice.lookup("102").is_some());
        assert!(hub.da_voice.lookup("100").is_some());
        assert!(rx.try_recv().is_err());
        assert!(hub.add(Kind::Preview).1.try_recv().is_err());
        let meta = hub.last("widgetVoice").unwrap().to_string();
        assert!(!meta.contains(URL) && !meta.contains("private-token"));
        hub.da_voice.close(&hub, false);
        receive(&hub, 103, Value::Null);
        assert!(hub.da_voice.lookup("100").is_none());
        assert!(hub.da_voice.state.lock().unwrap().clips.is_empty());
    }

    #[test]
    fn late_sound_wakes_only_the_matching_request() {
        let hub = SharedHub::default();
        setup(&hub);
        hub.da_voice.state.lock().unwrap().online = true;
        let copy = hub.clone();
        let pending = thread::spawn(move || copy.da_voice.lookup("22"));
        receive(&hub, 21, Value::Null);
        let silent = r#"["donation",{"alert_type":1,"id":"22","tts_url":null,"amount":1,"currency":"RUB"}]"#;
        hub.da_voice.receive(&hub, 0, parse(silent).unwrap());
        assert!(pending.join().unwrap().is_none());
        assert_eq!(hub.da_voice.lookup("21").unwrap().1, URL);
    }
}
