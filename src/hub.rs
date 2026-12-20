//! Связь потоков с веб-страницами: список подключённых по WebSocket страниц (аватар в OBS,
//! настройки), рассылка сообщений и очередь команд от страницы настроек к главному потоку.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::win;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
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
        if kind != Kind::Preview {
            Self::report_overlay(&clients);
        }
        if kind == Kind::Settings {
            self.settings_open.fetch_add(1, Ordering::AcqRel);
        }
        (id, rx)
    }

    fn report_overlay(clients: &[(u64, Kind, Sender<String>)]) {
        let count = clients
            .iter()
            .filter(|(_, kind, _)| *kind == Kind::Avatar)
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
            if kind == Kind::Avatar {
                Self::report_overlay(&c);
            }
            if kind == Kind::Settings {
                self.settings_open.fetch_sub(1, Ordering::AcqRel);
            }
        }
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

    /// Разослать и запомнить для новых страниц. Состояние OBS и счётчик мата показывает ещё
    /// и меню в трее — при их изменении будим главный поток.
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
        if matches!(key, "obs" | "swears") && old.as_deref() != Some(msg.as_str()) {
            win::notify_main(win::EV_REFRESH);
        }
    }

    // Текст доступен в настройках. В оверлей и предпросмотр отправляем его только с разрешения.
    pub fn alert(&self, mut event: Value) {
        let sticky = self.sticky.lock().unwrap();
        let clients = self.clients.lock().unwrap();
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
                && clients.iter().any(|(_, kind, _)| *kind == Kind::Avatar)
                && let Some(ticket) = self.voices.lock().unwrap().push(&event)
            {
                let mut live = event.clone();
                live["voice"] = ticket.into();
                spoken = Some(live.to_string());
            }
        }
        let msg = event.to_string();
        for (_, kind, tx) in clients.iter() {
            let out = match kind {
                Kind::Avatar => spoken.as_ref().unwrap_or(&msg),
                Kind::Preview => &msg,
                Kind::Settings => continue,
            };
            let _ = tx.send(out.clone());
        }
    }

    pub fn clear_alerts(&self, service: Option<&str>) {
        if service != Some("twitch") {
            self.voices.lock().unwrap().clear();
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
