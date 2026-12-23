//! Связь потоков с веб-страницами: список подключённых по WebSocket страниц (аватар в OBS,
//! настройки), рассылка сообщений и очередь команд от страницы настроек к главному потоку.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::win;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Страница кота внутри OBS.
    Obs,
    /// Та же страница в обычном браузере или другой программе.
    Avatar,
    Preview,
    Settings,
}

/// Команды от страницы настроек.
pub enum Cmd {
    /// Частичные настройки (JSON-объект с полями `Config`).
    Set(Value),
    /// Эмоция вручную: имя или "none"; "eat" — еда.
    Emotion(String),
    Integration(Value),
    OAuth(Value, Sender<Value>),
    /// Записать пример для обучения.
    Train(String),
    /// Удалить примеры класса.
    Untrain(String),
    RefreshMics,
    /// Обнулить счётчик мата.
    SwearReset,
    /// Проверить обновления сейчас.
    UpdateCheck,
    /// Поставить найденное обновление.
    UpdateInstall,
}

/// Сколько донат ждёт возвращения оверлея. Более старый остаётся только в истории.
const WAIT_OVERLAY: Duration = Duration::from_secs(1800);
/// Донат сейчас отправляет другой поток.
const SENDING: u64 = u64::MAX;

/// Новый донат, показ которого оверлей ещё не начал.
struct Held {
    seq: u64,
    since: Instant,
    event: Value,
    /// Каким страницам отправлен. Пусто — ждёт, когда в OBS откроется сцена с котом.
    to: Vec<u64>,
}

#[derive(Default)]
pub struct Hub {
    clients: Mutex<Vec<(u64, Kind, Sender<String>)>>,
    next_id: AtomicU64,
    pub voices: Mutex<crate::cat_voice::Queue>,
    pub da_voice: crate::alerts::widget::Bridge,
    settings_open: AtomicUsize,
    /// Последнее сообщение каждого типа — новые страницы получают их сразу при подключении.
    sticky: Mutex<BTreeMap<&'static str, String>>,
    cmds: Mutex<VecDeque<Cmd>>,
    held: Mutex<VecDeque<Held>>,
    /// После первого подключения OBS вкладка браузера оверлеем уже не считается:
    /// она не должна забирать у трансляции донаты и голос.
    obs_seen: AtomicBool,
}

pub type SharedHub = Arc<Hub>;

impl Hub {
    pub fn add(&self, kind: Kind) -> (u64, Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        // Снимок и регистрация под одной блокировкой с публикацией.
        let sticky = self.sticky.lock().unwrap();
        for (key, msg) in sticky.iter() {
            if matches!(
                *key,
                "donations" | "twitchHistory" | "widgetVoice" | "da" | "twitch"
            ) && kind != Kind::Settings
            {
                continue;
            }
            let _ = tx.send(msg.clone());
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut clients = self.clients.lock().unwrap();
        clients.push((id, kind, tx));
        if kind == Kind::Obs {
            self.obs_seen.store(true, Ordering::Release);
        }
        if kind != Kind::Preview {
            self.report_overlay(&clients);
        }
        if kind == Kind::Settings {
            self.settings_open.fetch_add(1, Ordering::AcqRel);
        }
        drop(clients);
        drop(sticky);
        if self.is_overlay(kind) {
            self.flush();
        }
        (id, rx)
    }

    fn is_overlay(&self, kind: Kind) -> bool {
        kind == Kind::Obs || (kind == Kind::Avatar && !self.obs_seen.load(Ordering::Acquire))
    }

    /// Отправить донаты, которые некому было показать.
    fn flush(&self) {
        let ready = {
            let clients = self.clients.lock().unwrap();
            let mut held = self.held.lock().unwrap();
            held.retain(|h| h.since.elapsed() < WAIT_OVERLAY);
            if !clients.iter().any(|(_, kind, _)| self.is_overlay(*kind)) {
                return;
            }
            held.iter_mut()
                .filter(|h| h.to.is_empty())
                .map(|h| {
                    h.to.push(SENDING);
                    (h.seq, h.event.clone())
                })
                .collect::<Vec<_>>()
        };
        for (seq, event) in ready {
            // Предпросмотр уже показал этот донат, когда он пришёл.
            self.show(event, Some(seq), false);
        }
    }

    /// Оверлей начал показ. Старая версия страницы номера не присылает:
    /// тогда считаем показанным всё, что ей отправили.
    pub fn presented(&self, id: u64, seq: Option<u64>) {
        let clients = self.clients.lock().unwrap();
        if !clients
            .iter()
            .any(|(client, kind, _)| *client == id && self.is_overlay(*kind))
        {
            return;
        }
        self.held.lock().unwrap().retain(|h| match seq {
            Some(seq) => h.seq != seq,
            None => !h.to.contains(&id),
        });
        drop(clients);
        self.send(true, r#"{"t":"presented"}"#);
    }

    fn report_overlay(&self, clients: &[(u64, Kind, Sender<String>)]) {
        let count = clients
            .iter()
            .filter(|(_, kind, _)| self.is_overlay(*kind))
            .count();
        let msg = serde_json::json!({"t":"overlays","count":count}).to_string();
        for (_, kind, tx) in clients {
            if *kind == Kind::Settings {
                let _ = tx.send(msg.clone());
            }
        }
    }

    pub fn remove(&self, id: u64) {
        let mut c = self.clients.lock().unwrap();
        if let Some(pos) = c.iter().position(|(i, ..)| *i == id) {
            let (_, kind, _) = c.remove(pos);
            if matches!(kind, Kind::Avatar | Kind::Obs) {
                self.report_overlay(&c);
                for h in self.held.lock().unwrap().iter_mut() {
                    h.to.retain(|client| *client != id);
                }
            }
            if kind == Kind::Settings {
                self.settings_open.fetch_sub(1, Ordering::AcqRel);
            }
        }
        drop(c);
        // Сцену сменили: очередь закрытой страницы покажет другая, если она открыта.
        self.flush();
    }

    /// Открыта ли сейчас страница настроек (тогда считаем и шлём живые полоски).
    pub fn settings_open(&self) -> bool {
        self.settings_open.load(Ordering::Acquire) > 0
    }

    /// Разослать всем (или только страницам настроек).
    pub fn send(&self, only_settings: bool, msg: &str) {
        let c = self.clients.lock().unwrap();
        for (_, kind, tx) in c.iter() {
            if !only_settings || *kind == Kind::Settings {
                let _ = tx.send(msg.to_string());
            }
        }
    }

    /// Разослать и запомнить для новых страниц. Состояние OBS, DonationAlerts и счётчик мата
    /// показывает ещё и трей — при их изменении будим главный поток.
    pub fn sticky(&self, key: &'static str, msg: String) {
        let mut sticky = self.sticky.lock().unwrap();
        if key == "cfg"
            && let Ok(v) = serde_json::from_str::<Value>(&msg)
        {
            let cfg = &v["cfg"];
            if cfg["donation_voice"] != true || cfg["voice_volume"] == 0 {
                self.voices.lock().unwrap().clear();
            } else if cfg["donation_messages"] != true {
                self.voices.lock().unwrap().hide_messages();
            }
        }
        let old = sticky.insert(key, msg.clone());
        self.send(
            matches!(
                key,
                "donations" | "twitchHistory" | "widgetVoice" | "da" | "twitch"
            ),
            &msg,
        );
        drop(sticky);
        if matches!(key, "obs" | "swears" | "da" | "widgetVoice") && old.as_deref() != Some(msg.as_str()) {
            win::notify_main(win::EV_REFRESH);
        }
    }

    /// Проба или повтор по кнопке: без оверлея ничего не откладываем.
    pub fn alert(&self, event: Value) {
        self.show(event, None, true);
    }

    /// Новое событие. Донат, который оверлей не успел показать, дождётся его и не пропадёт.
    /// Возвращает число оверлеев, которым событие отправлено.
    pub fn deliver(&self, event: Value) -> usize {
        let mut seq = None;
        if event["kind"] == "donation" {
            let mut held = self.held.lock().unwrap();
            if held.len() >= 40 {
                held.pop_front();
            }
            let number = self.next_id.fetch_add(1, Ordering::Relaxed);
            held.push_back(Held {
                seq: number,
                since: Instant::now(),
                event: event.clone(),
                to: vec![SENDING],
            });
            seq = Some(number);
        }
        self.show(event, seq, true)
    }

    // Текст доступен в настройках. В оверлей и предпросмотр отправляем его только с разрешения.
    fn show(&self, mut event: Value, seq: Option<u64>, preview: bool) -> usize {
        let sticky = self.sticky.lock().unwrap();
        let clients = self.clients.lock().unwrap();
        let to: Vec<_> = clients
            .iter()
            .filter(|(_, kind, _)| self.is_overlay(*kind))
            .map(|(id, ..)| *id)
            .collect();
        let overlays = to.len();
        if let Some(seq) = seq {
            let mut held = self.held.lock().unwrap();
            // Очередь успели сбросить — показывать уже нечего.
            let Some(h) = held.iter_mut().find(|h| h.seq == seq) else {
                return 0;
            };
            h.to = to;
        }
        let mut spoken = None;
        if event["kind"] == "donation" {
            let config = sticky
                .get("cfg")
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or_default();
            let cfg = &config["cfg"];
            if cfg["donation_messages"] != true {
                let fields = event.as_object_mut().unwrap();
                fields.remove("message");
                fields.remove("donationId");
            }
            if cfg["donation_voice"] == true
                && cfg["voice_volume"] != 0
                && event["recording"] != true
                && overlays > 0
                && let Some(ticket) = self.voices.lock().unwrap().push(&event)
            {
                spoken = Some(ticket);
            }
        }
        let plain = event.to_string();
        if let Some(seq) = seq {
            event["seq"] = seq.into();
        }
        if let Some(ticket) = spoken {
            event["voice"] = ticket.into();
        }
        let full = event.to_string();
        for (_, kind, tx) in clients.iter() {
            let out = match kind {
                _ if self.is_overlay(*kind) => &full,
                Kind::Avatar | Kind::Preview if preview => &plain,
                _ => continue,
            };
            let _ = tx.send(out.clone());
        }
        overlays
    }

    pub fn clear_alerts(&self, service: Option<&str>) {
        if service != Some("twitch") {
            self.voices.lock().unwrap().clear();
            self.held.lock().unwrap().clear();
        }
        self.send(
            false,
            &serde_json::json!({"t":"clearAlerts","service":service}).to_string(),
        );
    }

    /// Последнее сообщение типа `key` (JSON).
    pub fn last(&self, key: &str) -> Option<Value> {
        let s = self.sticky.lock().unwrap();
        s.get(key).and_then(|m| serde_json::from_str(m).ok())
    }

    pub fn push_cmd(&self, c: Cmd) {
        self.cmds.lock().unwrap().push_back(c);
        win::notify_main(win::EV_CMD);
    }

    pub fn take_cmds(&self) -> Vec<Cmd> {
        self.cmds.lock().unwrap().drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn embedded_preview_is_not_an_external_overlay() {
        let hub = Hub::default();
        let (_, settings) = hub.add(Kind::Settings);
        let (_, preview) = hub.add(Kind::Preview);
        let (id, overlay) = hub.add(Kind::Avatar);
        hub.alert(json!({"t":"alert","kind":"follow"}));
        hub.remove(id);
        assert!(preview.try_recv().is_ok() && overlay.try_recv().is_ok());
        let counts: Vec<_> = settings
            .try_iter()
            .map(|m| {
                serde_json::from_str::<Value>(&m).unwrap()["count"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(counts, [0, 1, 0]);
    }

    #[test]
    fn new_donation_waits_for_the_overlay_but_replays_do_not() {
        let hub = Hub::default();
        let (_, preview) = hub.add(Kind::Preview);
        let donation = |id: &str| json!({"t":"alert","kind":"donation","name":id});
        assert_eq!(hub.deliver(donation("ждёт")), 0);
        hub.alert(donation("повтор"));
        hub.deliver(json!({"t":"alert","kind":"follow","name":"фоллов"}));
        assert_eq!(preview.try_iter().count(), 3);
        let (id, overlay) = hub.add(Kind::Avatar);
        assert!(overlay.try_recv().unwrap().contains("ждёт"));
        assert!(overlay.try_recv().is_err());
        assert!(preview.try_recv().is_err());
        // Показанный донат второй раз не ждёт, а сброс очереди отменяет ожидание.
        hub.presented(id, None);
        hub.remove(id);
        hub.deliver(donation("сброшен"));
        hub.clear_alerts(Some("twitch"));
        assert_eq!(hub.held.lock().unwrap().len(), 1);
        hub.clear_alerts(None);
        assert!(hub.add(Kind::Avatar).1.try_recv().is_err());
    }

    #[test]
    fn donation_queued_in_a_closed_scene_returns_until_it_is_shown() {
        let hub = Hub::default();
        let next = |rx: &Receiver<String>| -> Value {
            serde_json::from_str(&rx.try_recv().unwrap()).unwrap()
        };
        let (a, one) = hub.add(Kind::Obs);
        for name in ["первый", "второй"] {
            hub.deliver(json!({"t":"alert","kind":"donation","name":name}));
        }
        let first = next(&one)["seq"].as_u64();
        assert!(first.is_some());
        hub.presented(a, first);
        // Сцену с котом закрыли до показа второго доната.
        hub.remove(a);
        let (b, two) = hub.add(Kind::Obs);
        let second = next(&two);
        assert_eq!(second["name"], "второй");
        assert!(two.try_recv().is_err());
        // Переход между двумя сценами с котом: новая открылась раньше, чем закрылась старая.
        let (c, three) = hub.add(Kind::Obs);
        assert!(three.try_recv().is_err());
        hub.remove(b);
        assert_eq!(next(&three)["name"], "второй");
        hub.presented(c, second["seq"].as_u64());
        hub.remove(c);
        assert!(hub.add(Kind::Obs).1.try_recv().is_err());
    }

    #[test]
    fn browser_tab_never_takes_a_donation_or_voice_from_obs() {
        let hub = Hub::default();
        hub.sticky(
            "cfg",
            json!({"t":"cfg","cfg":{"donation_voice":true,"voice_volume":50}}).to_string(),
        );
        let (tab, page) = hub.add(Kind::Avatar);
        let (obs, live) = hub.add(Kind::Obs);
        let last = |rx: &Receiver<String>| -> Value {
            serde_json::from_str(&rx.try_iter().last().unwrap()).unwrap()
        };
        let donation = json!({"t":"alert","kind":"donation","name":"Кот","amount":"1 RUB"});
        assert_eq!(hub.deliver(donation.clone()), 1);
        assert!(last(&live)["voice"].is_string());
        assert!(last(&page).get("voice").is_none());
        hub.presented(tab, None);
        hub.remove(obs);
        assert_eq!(hub.deliver(donation), 0);
        assert_eq!(hub.add(Kind::Obs).1.try_iter().count(), 3);
    }

    #[test]
    fn waiting_donation_keeps_privacy_and_gets_its_voice_on_arrival() {
        let hub = Hub::default();
        hub.deliver(json!({"t":"alert","kind":"donation","message":"Секрет","donationId":"5","amount":"1 RUB"}));
        hub.sticky(
            "cfg",
            json!({"t":"cfg","cfg":{"donation_messages":false,"donation_voice":true,"voice_volume":50}})
                .to_string(),
        );
        let (_, overlay) = hub.add(Kind::Avatar);
        let alert: Value = serde_json::from_str(&overlay.try_iter().last().unwrap()).unwrap();
        assert!(alert.get("message").is_none());
        assert!(alert["voice"].is_string());
    }

    #[test]
    fn speech_is_once_for_overlays_and_never_issued_for_recordings_or_twitch() {
        let hub = Hub::default();
        let (_, one) = hub.add(Kind::Avatar);
        let (_, two) = hub.add(Kind::Avatar);
        let (_, preview) = hub.add(Kind::Preview);
        let cfg = |show: bool| {
            hub.sticky(
                "cfg",
                json!({"t":"cfg","cfg":{
                    "donation_messages":show, "donation_voice":true, "voice_volume":75
                }})
                .to_string(),
            )
        };
        cfg(true);
        let event = json!({"t":"alert","kind":"donation","message":"Секрет","donationId":"88","name":"Кот","amount":"100 RUB"});
        hub.alert(event.clone());
        let next = |rx: &Receiver<String>| -> Value {
            let frame = rx.try_iter().last().unwrap();
            serde_json::from_str(&frame).unwrap()
        };
        let alert = next(&one);
        let ticket = alert["voice"].as_str().unwrap();
        assert_eq!(next(&two)["voice"], ticket);
        assert!(next(&preview).get("voice").is_none());
        cfg(false);
        let line = hub.voices.lock().unwrap().take(ticket).unwrap();
        assert!(!line.0.contains("Секрет"));
        assert!(line.1.is_none());
        hub.alert(event.clone());
        let hidden = next(&one);
        assert!(hidden.get("donationId").is_none());
        assert!(
            hub.voices
                .lock()
                .unwrap()
                .take(hidden["voice"].as_str().unwrap())
                .unwrap()
                .1
                .is_none()
        );
        assert!(hub.voices.lock().unwrap().take(ticket).is_none());
        for v in [
            json!({"t":"alert","kind":"donation","recording":true}),
            json!({"t":"alert","kind":"sub"}),
        ] {
            hub.alert(v);
            assert!(next(&one).get("voice").is_none());
        }
        hub.alert(event);
        let last = next(&one);
        hub.clear_alerts(Some("da"));
        assert!(
            hub.voices
                .lock()
                .unwrap()
                .take(last["voice"].as_str().unwrap())
                .is_none()
        );
    }

    #[test]
    fn private_donation_message_never_reaches_browser_without_opt_in() {
        let hub = Hub::default();
        let (_, avatar) = hub.add(Kind::Avatar);
        let (_, settings) = hub.add(Kind::Settings);
        let _overlay = settings.recv().unwrap();
        let alert = json!({"t":"alert","kind":"donation","message":"private","amount":"20 RUB"});
        for enabled in [false, true, false] {
            hub.sticky(
                "cfg",
                json!({"t":"cfg","cfg":{"donation_messages":enabled}}).to_string(),
            );
            hub.alert(alert.clone());
            let _cfg = avatar.recv().unwrap();
            let received: Value = serde_json::from_str(&avatar.recv().unwrap()).unwrap();
            assert_eq!(received.get("message").is_some(), enabled);
            assert_eq!(received["amount"], "20 RUB");
            assert_eq!(settings.try_iter().count(), 1);
        }
    }
}
